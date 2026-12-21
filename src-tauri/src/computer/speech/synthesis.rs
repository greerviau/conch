//! Supertonic 3 on ONNX Runtime. It runs only in the process that computes speech.

use super::RATE;
use ort::{
    inputs,
    session::{Session, builder::GraphOptimizationLevel},
    value::Tensor,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

type Failure = Box<dyn std::error::Error>;
/// A tensor as its shape and its values.
type Shaped = (Vec<i64>, Vec<f32>);

/// The languages of the model. `na` is for text in an unknown one.
const LANGUAGES: [&str; 31] = [
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu",
    "id", "it", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];
/// Two threads leave the rest of the Mac to the apps in use.
const THREADS: usize = 2;
/// The samples that one step of the latent covers, and its size.
const STEP: usize = 512 * 6;
const DEPTH: usize = 144;
/// How much faster than the model's own pace it speaks.
const PACE: f32 = 1.05;

struct Style {
    sound: Shaped,
    duration: Shaped,
}
pub struct Engine {
    folder: PathBuf,
    duration: Session,
    encoder: Session,
    estimator: Session,
    vocoder: Session,
    /// The id of each character, by its code point.
    ids: Vec<i64>,
    styles: HashMap<String, Style>,
}

fn json(path: PathBuf) -> Result<Value, Failure> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
fn shaped(value: &Value) -> Result<Shaped, Failure> {
    fn flatten(value: &Value, into: &mut Vec<f32>) {
        match value {
            Value::Array(all) => all.iter().for_each(|one| flatten(one, into)),
            one => into.push(one.as_f64().unwrap_or_default() as f32),
        }
    }
    let shape = value["dims"].as_array().ok_or("a style without a shape")?;
    let mut data = vec![];
    flatten(&value["data"], &mut data);
    Ok((shape.iter().filter_map(Value::as_i64).collect(), data))
}
/// The language tag for `text`. A profile that detects the language says nothing about it.
fn tag<'a>(language: &'a str, text: &str) -> &'a str {
    if LANGUAGES.contains(&language) {
        language
    } else if text.is_ascii() {
        "en"
    } else {
        "na"
    }
}
/// Normal noise that is the same each time, so a sentence always sounds the same.
struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 + 0.5) / 16_777_216.0
    }
    fn next(&mut self) -> f32 {
        let radius = (-2.0 * self.uniform().ln()).sqrt();
        radius * (std::f32::consts::TAU * self.uniform()).cos()
    }
}

impl Engine {
    pub fn load(folder: &Path) -> Result<Self, Failure> {
        let environment = ort::init().with_telemetry(false).build()?;
        let session = |name: &str| -> Result<Session, Failure> {
            Ok(Session::builder(&environment)?
                .with_optimization_level(GraphOptimizationLevel::Level3)?
                .with_intra_threads(THREADS)?
                .commit_from_file(folder.join(name))?)
        };
        let ids = json(folder.join("unicode_indexer.json"))?;
        let ids = ids.as_array().ok_or("no list of characters")?;
        Ok(Self {
            folder: folder.into(),
            duration: session("duration_predictor.onnx")?,
            encoder: session("text_encoder.onnx")?,
            estimator: session("vector_estimator.onnx")?,
            vocoder: session("vocoder.onnx")?,
            ids: ids.iter().map(|id| id.as_i64().unwrap_or(-1)).collect(),
            styles: HashMap::new(),
        })
    }
    fn style(&mut self, voice: &str) -> Result<&Style, Failure> {
        if !self.styles.contains_key(voice) {
            let found = json(self.folder.join(format!("{voice}.json")))?;
            let style = Style {
                sound: shaped(&found["style_ttl"])?,
                duration: shaped(&found["style_dp"])?,
            };
            self.styles.insert(voice.into(), style);
        }
        Ok(&self.styles[voice])
    }
    pub fn sound(
        &mut self,
        text: &str,
        voice: &str,
        language: &str,
        steps: usize,
    ) -> Result<Vec<i16>, Failure> {
        let style = self.style(voice)?;
        let sound_style = Tensor::from_array(style.sound.clone())?;
        let duration_style = Tensor::from_array(style.duration.clone())?;
        let language = tag(language, text);
        // Without a mark at the end the last word is cut off.
        let stop = if super::ended(text) { "" } else { "." };
        let text = format!("<{language}>{text}{stop}</{language}>");
        let ids: Vec<i64> = text
            .nfkd()
            .map(|c| self.ids.get(c as usize).copied().unwrap_or(-1))
            .collect();
        let length = ids.len();
        let ids = Tensor::from_array(([1, length], ids))?;
        let text_mask = Tensor::from_array(([1, 1, length], vec![1f32; length]))?;
        let seconds = {
            let found = self.duration.run(
                inputs! {"text_ids" => &ids, "style_dp" => &duration_style, "text_mask" => &text_mask},
            )?;
            found["duration"].try_extract_tensor::<f32>()?.1[0] / PACE
        };
        let words = {
            let found = self.encoder.run(
                inputs! {"text_ids" => &ids, "style_ttl" => &sound_style, "text_mask" => &text_mask},
            )?;
            let (shape, data) = found["text_emb"].try_extract_tensor::<f32>()?;
            Tensor::from_array((shape.to_vec(), data.to_vec()))?
        };
        let samples = (seconds * RATE as f32) as usize;
        let frames = samples.div_ceil(STEP);
        let mask = Tensor::from_array(([1, 1, frames], vec![1f32; frames]))?;
        let total = Tensor::from_array(([1], vec![steps as f32]))?;
        let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
        let mut latent: Vec<f32> = (0..DEPTH * frames).map(|_| noise.next()).collect();
        for step in 0..steps {
            let noisy = Tensor::from_array(([1, DEPTH, frames], latent))?;
            let current = Tensor::from_array(([1], vec![step as f32]))?;
            let found = self.estimator.run(inputs! {
                "noisy_latent" => &noisy, "text_emb" => &words, "style_ttl" => &sound_style,
                "latent_mask" => &mask, "text_mask" => &text_mask,
                "current_step" => &current, "total_step" => &total
            })?;
            latent = found["denoised_latent"]
                .try_extract_tensor::<f32>()?
                .1
                .to_vec();
        }
        let latent = Tensor::from_array(([1, DEPTH, frames], latent))?;
        let found = self.vocoder.run(inputs! {"latent" => &latent})?;
        let wave = found["wav_tts"].try_extract_tensor::<f32>()?.1;
        let loud = |sample: &f32| (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        Ok(wave.iter().take(samples).map(loud).collect())
    }
}
