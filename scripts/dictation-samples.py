"""Write repeatable dictation_check inputs using macOS voices, without playback.

    uv run scripts/dictation-samples.py .runtime/dictations

Use a fresh directory. For a run with repository context, put the indexed
spellings in vocabulary.json, for example ["parseTree", "readFile", "writeBuffer"].
"""

import array
import json
import math
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import wave

RATE = 16_000
OUT = Path(sys.argv[1])
OUT.mkdir(parents=True, exist_ok=True)
rng = random.Random(1901)


def say(voice, text, rate=162):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "speech.wav"
        subprocess.run(
            [
                "say",
                "-v",
                voice,
                "-r",
                str(rate),
                "-o",
                path,
                "--data-format=LEI16@16000",
                text,
            ],
            check=True,
        )
        with wave.open(str(path)) as wav:
            assert wav.getparams()[:3] == (1, 2, RATE)
            return array.array("h", wav.readframes(wav.getnframes()))


def quiet(seconds):
    return array.array("h", [0]) * int(seconds * RATE)


def breath():
    # Filtered noise with a slow attack and decay, a proxy for breathing.
    samples = quiet(0.6)
    level = 0
    for i in range(len(samples)):
        level = 0.8 * level + rng.uniform(-500, 500)
        samples[i] = int(level * math.sin(math.pi * i / len(samples)))
    return samples


def save(name, words, samples, noise=0):
    if noise:
        for i, sample in enumerate(samples):
            samples[i] = int(sample * 0.5) + rng.randint(-noise, noise)
    with wave.open(str(OUT / f"{name}.wav"), "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", ""))
        wav.writeframes(samples.tobytes())
    (OUT / f"{name}.txt").write_text(words + "\n", encoding="ascii")


def paused(name, voice, parts):
    samples = quiet(0.3)
    for i, part in enumerate(parts):
        if i:
            samples += quiet(1.1)
        samples += say(voice, part, 120)
    samples += breath() + quiet(0.6)
    save(name, " ".join(parts), samples, 65)


paused(
    "garden",
    "Samantha",
    [
        "After we finish putting the boxes away and cleaning the house I was thinking we could go down to the garden after lunch and check whether there is still enough space at the end of the path for the",
        "new table that we have been keeping in the garage since last summer and the other chairs that we bought last week and while we are there we should probably take a look at the little gate because",
        "the paint is starting to come off again.",
    ],
)
paused(
    "travel",
    "Daniel",
    [
        "We are planning to take a trip with the children this afternoon and we have been looking at the weather all morning and the only thing we need to decide before we leave the house is whether",
        "we should walk across the park and meet the rest of the family there or get the train or take the bus all the way to the station and then walk down to the river to see if",
        "we can find a good place to sit.",
    ],
)
paused(
    "sentences",
    "Samantha",
    [
        "I am going to be away for most of the afternoon and I will leave the key under the mat by the front door so you can let yourself in when you get home from work.",
        "London is the next stop. I will call you from there.",
    ],
)

# Simulate a cut in running speech. The reference ends at the last full word.
start = say(
    "Daniel",
    "so the only thing that matters is that somebody can pick it up and get started without having to ask anybody else for help",
)
end = say(
    "Daniel",
    "but if we could just look at the last page together and make sure we have all the numbers in the right order",
)
cut = random.Random(68)
audio = start[cut.randrange(4500, 19000) :] + end[: cut.randrange(25000, 65000)]
save(
    "cut",
    "That matters is that somebody can pick it up and get started without having to ask anybody else for help. But if we could just look at the last page together and make sure we have",
    array.array("h", (int(v * 0.22) + cut.randint(-228, 228) for v in audio)),
)

for name, voice, words in [
    ("short", "Daniel", "Please leave the back door open."),
    (
        "ordinary",
        "Samantha",
        "The database should have a separate column for the format of each file.",
    ),
    ("trailing", "Daniel", "Please close the window when you are done."),
    ("quiet", "Samantha", "We need to keep the last word."),
]:
    audio = say(voice, words)
    if name == "quiet":
        audio = array.array("h", (v // 16 for v in audio))
    save(name, words, audio + quiet(3 if name == "trailing" else 0.4), 50)

save("silence", "", quiet(2))
save("room", "", quiet(3), 170)
save("breath", "", quiet(0.5) + breath() + quiet(1), 48)

# The spoken phrases do not occur in the samples, isolating the effect of the hint.
terms = [
    "FORMAT",
    "loop",
    "F#",
    "Pineapple",
    "Database",
    "variable",
    "Milestone",
    "Manual.md",
]
mappings = [
    dict(phrase=f"alias {i}", replacement=t, enabled=True, repository=None)
    for i, t in enumerate(terms)
]
(OUT / "mappings.json").write_text(json.dumps(mappings), encoding="ascii")
