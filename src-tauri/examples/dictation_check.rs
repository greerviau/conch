//! Feed 16 kHz mono WAV files and their case-sensitive .txt references through normal
//! dictation with Basic cleanup. Generate a set with scripts/dictation-samples.py.
//! Usage: cargo run --example dictation_check -- <workers dir> <model> <clips dir> [rounds]
//! Optional mappings.json in the clips directory holds the profile's mappings.
//! Optional vocabulary.json holds a list of indexed spellings.
//! Time runs at normal speed from the first background job. Stop to text includes recognition
//! and preparation, and excludes microphone and delivery.
use conch_lib::{
    chunk::{Chunker, RATE},
    core, inference,
    pipeline::Transcriber,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default, Clone, Copy, Debug)]
struct Counts {
    inserted: usize,
    lost: usize,
    changed: usize,
    capitals: usize,
    missing_capitals: usize,
}

impl Counts {
    fn errors(self) -> usize {
        self.inserted + self.lost + self.changed
    }
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .collect()
}

// Carry the counts along the minimum edit path. Only aligned words with a lowercase
// initial in the reference can have a spurious capital, even after an invented period.
fn score(reference: &str, result: &str) -> Counts {
    let got = words(result);
    let mut row: Vec<Counts> = (0..=got.len())
        .map(|inserted| Counts {
            inserted,
            ..Counts::default()
        })
        .collect();
    for expected in words(reference) {
        let mut diagonal = row[0];
        row[0].lost += 1;
        for (j, actual) in got.iter().enumerate() {
            let mut change = diagonal;
            if expected.to_lowercase() != actual.to_lowercase() {
                change.changed += 1;
            } else if expected.starts_with(char::is_lowercase)
                && actual.starts_with(char::is_uppercase)
            {
                change.capitals += 1;
            } else if expected.starts_with(char::is_uppercase)
                && actual.starts_with(char::is_lowercase)
            {
                change.missing_capitals += 1;
            }
            diagonal = row[j + 1];
            let mut drop_word = diagonal;
            drop_word.lost += 1;
            let mut insert = row[j];
            insert.inserted += 1;
            row[j + 1] = [change, drop_word, insert]
                .into_iter()
                .min_by_key(|c| (c.errors(), c.capitals + c.missing_capitals))
                .unwrap();
        }
    }
    row[got.len()]
}

struct Workers(PathBuf);
impl Drop for Workers {
    fn drop(&mut self) {
        inference::shutdown(&self.0);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let workers = Workers(PathBuf::from(&args[1]));
    let model = PathBuf::from(&args[2]);
    let dir = PathBuf::from(&args[3]);
    let rounds: usize = args.get(4).map_or(1, |rounds| rounds.parse().unwrap());
    let mut snapshot = core::Snapshot::default();
    let mappings = dir.join("mappings.json");
    if mappings.exists() {
        snapshot.mappings = serde_json::from_slice(&std::fs::read(mappings).unwrap()).unwrap();
    }
    let vocabulary = dir.join("vocabulary.json");
    if vocabulary.exists() {
        let terms: Vec<String> =
            serde_json::from_slice(&std::fs::read(vocabulary).unwrap()).unwrap();
        snapshot.vocabulary = terms
            .into_iter()
            .map(|text| core::Vocabulary {
                text,
                ..Default::default()
            })
            .collect();
        snapshot.vocabulary.warm("en");
    }
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .collect();
    paths.sort();
    let worker = inference::new_worker();
    inference::preload(&workers.0, &model, inference::Kind::Whisper, &worker, false).unwrap();
    let mut total = Counts::default();
    let mut times = vec![];
    let mut spoken = 0;
    for _ in 0..rounds {
        for path in &paths {
            let mut reader = hound::WavReader::open(path).unwrap();
            assert_eq!(
                (reader.spec().sample_rate, reader.spec().channels),
                (RATE as u32, 1)
            );
            let samples: Vec<f32> = reader
                .samples::<i16>()
                .map(|s| s.unwrap() as f32 / i16::MAX as f32)
                .collect();
            let reference = std::fs::read_to_string(path.with_extension("txt")).unwrap();
            let recording = inference::ChunkRecognizer::new(
                "en",
                &workers.0,
                &model,
                &core::recognition_hint(&snapshot),
                &worker,
                false,
            );
            let transcriber = Transcriber::start(|| (), move |wav, _| recording.transcribe(wav));
            let mut chunker = Chunker::default();
            let step = RATE / 10;
            let mut clock = None;
            for end in (step..samples.len()).step_by(step) {
                if let Some(range) = chunker.poll(&samples[..end]) {
                    clock.get_or_insert_with(Instant::now);
                    transcriber.push(samples[range].to_vec());
                }
                if let Some(at) = clock.as_mut() {
                    *at +=
                        Duration::from_secs_f64(step.min(samples.len() - end) as f64 / RATE as f64);
                    std::thread::sleep(at.saturating_duration_since(Instant::now()));
                }
            }
            let stopped = Instant::now();
            if let Some(range) = chunker.tail(&samples) {
                transcriber.push_tail(samples[range].to_vec(), None);
            }
            let done = transcriber.finish_for(&snapshot).unwrap();
            let result = core::prepare(&done.text, &snapshot);
            let elapsed = stopped.elapsed().as_millis();
            let counts = score(&reference, &result.text);
            if !reference.trim().is_empty() {
                times.push(elapsed);
            }
            spoken += words(&reference).len();
            total.inserted += counts.inserted;
            total.lost += counts.lost;
            total.changed += counts.changed;
            total.capitals += counts.capitals;
            total.missing_capitals += counts.missing_capitals;
            println!(
                "{} {elapsed} ms {counts:?} {:?}",
                path.display(),
                done.parts
            );
        }
    }
    times.sort_unstable();
    assert!(spoken > 0);
    let median = (times[(times.len() - 1) / 2] + times[times.len() / 2]) as f64 / 2.;
    println!(
        "{spoken} words, {total:?}, WER {:.2}%, median stop to text for speech {median} ms",
        100. * total.errors() as f64 / spoken as f64
    );
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_insertions_deletions_substitutions_and_case() {
        let counts = score(
            "Call Sam when the meeting ends. Come back.",
            "Call Sam Now When the meeting ends, come home.",
        );
        assert_eq!(
            (
                counts.inserted,
                counts.lost,
                counts.changed,
                counts.capitals
            ),
            (1, 0, 1, 1)
        );
        let counts = score("Leave the room", "Leave room");
        assert_eq!((counts.inserted, counts.lost), (0, 1));
        assert_eq!(score("", "Made up words").inserted, 3);
        assert_eq!(
            score("Keep Jane here", "keep jane here").missing_capitals,
            2
        );
    }
}
