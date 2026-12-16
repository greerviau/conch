//! Wake words that the user trained with openWakeWord, as ONNX files.
//! Two models that every such file shares turn sound into features. They are downloaded with the
//! first file.

use crate::inference::{Remote, fetch};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The largest file that can be a wake word. They have about 1 MB.
const LARGEST: u64 = 20_000_000;
const SHARED: [Remote; 2] = [
    Remote {
        name: "melspectrogram.onnx",
        url: "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/melspectrogram.onnx",
        sha256: "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f",
        size: 1_087_958,
    },
    Remote {
        name: "embedding_model.onnx",
        url: "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/embedding_model.onnx",
        sha256: "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f",
        size: 1_326_578,
    },
];

/// A wake word that comes from a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WakeModel {
    /// The name of Conch's copy.
    pub file: String,
    /// The words to say, which the widget names.
    pub name: String,
}
impl WakeModel {
    /// Whether the file is one of Conch's copies and not a path to somewhere else.
    pub fn usable(&self) -> bool {
        copy(&self.file) && !self.name.is_empty()
    }
}
/// Whether `file` is a name that Conch gives to its copies.
fn copy(file: &str) -> bool {
    let id = file.strip_suffix(".onnx").unwrap_or_default();
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
}
fn folder(data: &Path) -> PathBuf {
    data.join("wake")
}
/// The words that the name of a file stands for: "hey_jarvis_v0.1.onnx" is "Hey Jarvis".
fn words(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let version = |word: &&str| {
        let digits = word.strip_prefix(['v', 'V']).unwrap_or(word);
        !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let words = stem.split(['_', '-', ' ']).filter(|word| !word.is_empty());
    let words = words.take_while(|word| !version(word)).map(|word| {
        let mut letters = word.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string());
        first.unwrap_or_default() + letters.as_str()
    });
    words.collect::<Vec<_>>().join(" ")
}
/// Copies the wake word at `path` when it works.
pub fn import(data: &Path, path: &Path) -> Result<WakeModel, String> {
    if path.extension().is_none_or(|end| end != "onnx") {
        return Err("Choose an openWakeWord file that ends in .onnx".into());
    }
    let size = std::fs::metadata(path).map_err(|_| "Cannot read this file")?;
    if size.len() > LARGEST {
        return Err("This file is too large for a wake word".into());
    }
    let folder = folder(data);
    for file in &SHARED {
        let have = std::fs::metadata(folder.join(file.name));
        if !have.is_ok_and(|have| have.len() == file.size) {
            fetch(&folder, file, "Wake word", |_, _| ())?;
        }
    }
    let model = WakeModel {
        file: format!("{}.onnx", uuid::Uuid::new_v4()),
        name: Some(words(path))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Wake word".into()),
    };
    std::fs::copy(path, folder.join(&model.file)).map_err(|_| "Cannot copy this file")?;
    let works = Detector::load(data).and_then(|mut detector| detector.check(&model));
    if let Err(error) = works {
        let _ = std::fs::remove_file(folder.join(&model.file));
        return Err(error);
    }
    Ok(model)
}
/// Removes the copies that the settings no longer name.
pub fn sweep(data: &Path, kept: &[WakeModel]) {
    let Ok(files) = std::fs::read_dir(folder(data)) else {
        return;
    };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if copy(&name) && !kept.iter().any(|model| model.file == name) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub use native::Detector;
#[cfg(target_os = "macos")]
mod native {
    use super::super::phrase::Sensitivity;
    use super::{WakeModel, folder};
    use crate::chunk::RATE;
    use ort::{
        environment::Environment,
        inputs,
        session::{Session, builder::GraphOptimizationLevel},
        value::Tensor,
    };
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    type Failure = Box<dyn std::error::Error>;
    /// How long a wake word may take for a second of sound.
    const SLOW: Duration = Duration::from_secs(1);
    /// The frames of sound in one feature, between two features, and bands of each frame.
    const WINDOW: usize = 76;
    const STEP: usize = 8;
    const BANDS: usize = 32;
    /// Samples between two frames, and the samples after the start of the last frame.
    const HOP: usize = 160;
    const REST: usize = 240;
    /// The features that a wake word looks at, and the numbers in each.
    const FEATURES: usize = 16;
    const DEPTH: usize = 96;
    /// Silence before the sound, so a wake word at its start has enough before it.
    const BEFORE: usize = 2 * RATE;

    pub struct Detector {
        folder: PathBuf,
        frames: Session,
        features: Session,
        words: HashMap<String, Session>,
    }
    /// The runtime allows one environment in a process, even after that one is gone.
    fn environment() -> Result<&'static Environment, Failure> {
        static ENVIRONMENT: OnceLock<Option<Environment>> = OnceLock::new();
        let environment =
            ENVIRONMENT.get_or_init(|| ort::init().with_telemetry(false).build().ok());
        Ok(environment.as_ref().ok_or("no environment")?)
    }
    fn session(path: PathBuf) -> Result<Session, Failure> {
        Ok(Session::builder(environment()?)?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(1)?
            .commit_from_file(path)?)
    }
    impl Detector {
        pub fn load(data: &Path) -> Result<Self, String> {
            let load = || -> Result<Self, Failure> {
                let folder = folder(data);
                Ok(Self {
                    frames: session(folder.join("melspectrogram.onnx"))?,
                    features: session(folder.join("embedding_model.onnx"))?,
                    folder,
                    words: HashMap::new(),
                })
            };
            load().map_err(|_| "The wake word files are damaged. Add the wake word again".into())
        }
        /// The features of `audio`, one for each 80 ms.
        fn features(&mut self, audio: &[f32]) -> Result<Vec<f32>, Failure> {
            let mut sound = vec![0.0; BEFORE];
            // The models expect 16-bit samples.
            sound.extend(audio.iter().map(|sample| (sample * 32767.0).round()));
            let sound = Tensor::from_array(([1, sound.len()], sound))?;
            let outputs = self.frames.run(inputs!["input" => sound])?;
            let (_, frames) = outputs[0].try_extract_tensor::<f32>()?;
            let frames: Vec<f32> = frames.iter().map(|level| level / 10.0 + 2.0).collect();
            drop(outputs);
            let count = (frames.len() / BANDS).saturating_sub(WINDOW) / STEP + 1;
            let windows = (0..count).flat_map(|i| {
                let from = i * STEP * BANDS;
                frames[from..from + WINDOW * BANDS].iter().copied()
            });
            let windows: Vec<f32> = windows.collect();
            let windows = Tensor::from_array(([count, WINDOW, BANDS, 1], windows))?;
            let outputs = self.features.run(inputs!["input_1" => windows])?;
            let (_, features) = outputs[0].try_extract_tensor::<f32>()?;
            Ok(features.to_vec())
        }
        /// Where `model` first answers with at least `threshold`, in samples of the sound.
        fn first(
            &mut self,
            model: &WakeModel,
            features: &[f32],
            threshold: f32,
        ) -> Result<Option<usize>, Failure> {
            if !self.words.contains_key(&model.file) {
                let loaded = session(self.folder.join(&model.file))?;
                self.words.insert(model.file.clone(), loaded);
            }
            let Some(word) = self.words.get_mut(&model.file) else {
                return Ok(None);
            };
            let name = word.inputs().first().ok_or("no input")?.name().to_string();
            let count = features.len() / DEPTH;
            for last in FEATURES..=count {
                let seen = features[(last - FEATURES) * DEPTH..last * DEPTH].to_vec();
                let seen = Tensor::from_array(([1, FEATURES, DEPTH], seen))?;
                let outputs = word.run(inputs![name.as_str() => seen])?;
                let (_, score) = outputs[0].try_extract_tensor::<f32>()?;
                let score = *score.first().ok_or("no score")?;
                if score >= threshold {
                    let end = ((last - 1) * STEP + WINDOW) * HOP + REST;
                    return Ok(Some(end.saturating_sub(BEFORE)));
                }
            }
            Ok(None)
        }
        /// Whether `model` is a wake word that this can run.
        pub fn check(&mut self, model: &WakeModel) -> Result<(), String> {
            let features = self.features(&vec![0.0; RATE]);
            let start = Instant::now();
            // Silence may not wake Conch at any sensitivity.
            let least = Sensitivity::High.score();
            let tried = features.and_then(|features| self.first(model, &features, least));
            match tried {
                Ok(None) if start.elapsed() > SLOW => Err("This wake word is too slow".into()),
                Ok(None) => Ok(()),
                Ok(Some(_)) => Err("This wake word answers to silence".into()),
                Err(_) => Err("This is no openWakeWord file, or one that Conch cannot use".into()),
            }
        }
        /// Where the first of the wake words `models` ends in `audio`.
        pub fn find(
            &mut self,
            audio: &[f32],
            models: &[WakeModel],
            threshold: f32,
        ) -> Option<usize> {
            let features = self.features(audio).ok()?;
            let ends = models.iter().filter_map(|model| {
                // A file that is gone or broken keeps no other from working.
                self.first(model, &features, threshold).ok().flatten()
            });
            ends.min()
        }
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::WakeModel;
    use std::path::Path;
    pub struct Detector;
    impl Detector {
        pub fn load(_: &Path) -> Result<Self, String> {
            Err("Wake word files need a Mac".into())
        }
        pub fn check(&mut self, _: &WakeModel) -> Result<(), String> {
            Ok(())
        }
        pub fn find(&mut self, _: &[f32], _: &[WakeModel], _: f32) -> Option<usize> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_after_the_words_it_listens_for() {
        for (path, name) in [
            ("/x/hey_jarvis_v0.1.onnx", "Hey Jarvis"),
            ("okay-computer.onnx", "Okay Computer"),
            ("Hey Conch 2.onnx", "Hey Conch"),
            ("v2.onnx", ""),
        ] {
            assert_eq!(words(path.as_ref()), name, "{path}");
        }
    }
    #[test]
    fn only_a_copy_that_conch_made_is_used() {
        let model = |file: &str, name: &str| WakeModel {
            file: file.into(),
            name: name.into(),
        };
        let copy = format!("{}.onnx", uuid::Uuid::new_v4());
        assert!(model(&copy, "Hey Conch").usable());
        assert!(!model(&copy, "").usable());
        for file in ["../../secret.onnx", "a.onnx", &format!("../{copy}"), ""] {
            assert!(!model(file, "Hey Conch").usable(), "{file}");
        }
    }
    #[test]
    fn another_file_is_refused_before_anything_is_downloaded() {
        let data = tempfile::tempdir().unwrap();
        let text = data.path().join("notes.txt");
        std::fs::write(&text, "x").unwrap();
        assert!(import(data.path(), &text).unwrap_err().contains(".onnx"));
        let huge = data.path().join("huge.onnx");
        std::fs::File::create(&huge)
            .unwrap()
            .set_len(LARGEST + 1)
            .unwrap();
        assert!(
            import(data.path(), &huge)
                .unwrap_err()
                .contains("too large")
        );
        assert!(import(data.path(), &data.path().join("no.onnx")).is_err());
        assert!(!folder(data.path()).exists());
    }
    #[test]
    fn copies_without_a_setting_are_removed_and_the_shared_models_stay() {
        let data = tempfile::tempdir().unwrap();
        let folder = folder(data.path());
        sweep(data.path(), &[]);
        std::fs::create_dir_all(&folder).unwrap();
        let copy = || format!("{}.onnx", uuid::Uuid::new_v4());
        let (saved, old) = (copy(), copy());
        // What the user put there is not Conch's to remove.
        let own = [
            "melspectrogram.onnx",
            "notes.txt",
            "take 1.onnx",
            "00000000000000000000000000000000.onnx",
        ];
        for name in own.into_iter().chain([&*saved, &*old]) {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        let kept = WakeModel {
            file: saved.clone(),
            name: "Hey".into(),
        };
        sweep(data.path(), &[kept]);
        let mut left: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let mut expected = own.map(str::to_string).to_vec();
        expected.push(saved);
        expected.sort();
        assert_eq!(left, expected);
    }
    /// Needs a folder with openWakeWord's `hey_jarvis_v0.1.onnx`, recordings of 16 kHz named
    /// `yes_*.wav` and `no_*.wav`, and models that are no wake word named `bad_*.onnx` in
    /// `CONCH_WAKE`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn a_real_wake_word_is_found_where_it_ends() {
        let folder = PathBuf::from(std::env::var("CONCH_WAKE").unwrap());
        let data = tempfile::tempdir().unwrap();
        let model = import(data.path(), &folder.join("hey_jarvis_v0.1.onnx")).unwrap();
        assert_eq!(model.name, "Hey Jarvis");
        let broken = folder.join("broken.onnx");
        std::fs::write(&broken, "no model").unwrap();
        assert!(import(data.path(), &broken).is_err());
        let mut detector = Detector::load(data.path()).unwrap();
        for file in std::fs::read_dir(&folder).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("bad_") {
                let refused = import(data.path(), &path).expect_err(&name);
                println!("{name}: {refused}");
            }
            if !name.ends_with(".wav") {
                continue;
            }
            let mut wav = hound::WavReader::open(&path).unwrap();
            let audio: Vec<f32> = wav
                .samples::<i16>()
                .map(|sample| f32::from(sample.unwrap()) / 32768.0)
                .collect();
            let start = std::time::Instant::now();
            let found = detector.find(&audio, std::slice::from_ref(&model), 0.5);
            println!("{name}: {found:?} in {:?}", start.elapsed());
            if name.starts_with("yes") {
                let end = found.expect(&name) as f32 / 16_000.0;
                assert!((0.6..1.2).contains(&end), "{name}: {end}");
            } else {
                assert_eq!(found, None, "{name}");
            }
        }
    }
}
