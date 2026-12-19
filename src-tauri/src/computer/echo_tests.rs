use super::*;

/// Sound that changes all the time, as speech does, with a `seed` for each speaker. It has little
/// above 3 kHz, so a slow microphone hears the same.
fn speech(seed: u64, rate: usize, seconds: f64) -> Vec<f32> {
    let mut state = seed;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u32 << 23) as f32 - 1.0
    };
    let pull = 1.0 - (-std::f32::consts::TAU * 1_500.0 / rate as f32).exp();
    let (mut loud, mut smooth) = (0.0, [0.0; 4]);
    (0..(rate as f64 * seconds) as usize)
        .map(|i| {
            if i % (rate / 8) == 0 {
                loud = noise().abs();
            }
            let mut sound = noise();
            for stage in &mut smooth {
                *stage += pull * (sound - *stage);
                sound = *stage;
            }
            sound * loud
        })
        .collect()
}
fn decibels(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32;
    10.0 * power.max(1e-12).log10()
}
/// What a microphone at `rate` hears of `played`, which has the rate `from` and leaves two
/// speakers: each has its own way through the room, `delay` seconds long. The clock of the
/// speakers is off by `drift`.
fn room(played: &[[f32; 2]], from: f64, rate: f64, delay: f64, drift: f64) -> Vec<f32> {
    let ways = [
        [(0.0, 0.5), (0.011, 0.2), (0.047, 0.1)],
        [(0.002, 0.4), (0.019, 0.25), (0.063, 0.08)],
    ];
    let length = (played.len() as f64 / from * rate) as usize;
    let at = |time: f64, side: usize| {
        let place = time * from * (1.0 + drift);
        let whole = place.floor();
        if whole < 0.0 || whole as usize + 1 >= played.len() {
            return 0.0;
        }
        let part = (place - whole) as f32;
        played[whole as usize][side] * (1.0 - part) + played[whole as usize + 1][side] * part
    };
    (0..length)
        .map(|i| {
            let time = i as f64 / rate - delay;
            (0..2)
                .flat_map(|side| ways[side].map(|(late, part)| at(time - late, side) * part))
                .sum()
        })
        .collect()
}
/// Gives both sounds to a cleaner in the pieces that macOS sends, and returns what it lets through.
/// What the Mac plays arrives `late` seconds after its time.
fn clean(
    heard: &[f32],
    rate: f64,
    played: &[[f32; 2]],
    from: f64,
    late: f64,
    drift: f64,
) -> Vec<f32> {
    let mut cleaner = Cleaner::new(rate);
    cleaner.start(from);
    let (mut out, mut given) = (vec![], 0);
    for (i, piece) in heard.chunks(512).enumerate() {
        let at = (i * 512) as f64 / rate;
        cleaner.hear(piece, 100.0 + at);
        let known = ((at - late) * from * (1.0 + drift)).max(0.0) as usize;
        while given + 480 <= known.min(played.len()) {
            let time = given as f64 / (from * (1.0 + drift));
            cleaner.play(&played[given..given + 480], 100.0 + time);
            given += 480;
        }
        out.extend(cleaner.take());
    }
    out
}
/// The loudness of the sound of the Mac before and after, from the third second on.
fn left(rate: f64, from: f64, delay: f64, late: f64, drift: f64) -> (f32, f32) {
    let (one, other) = (
        speech(7, from as usize, 5.0),
        speech(99, from as usize, 5.0),
    );
    // A voice in the middle and something of its own on each side.
    let played: Vec<[f32; 2]> = (0..one.len())
        .map(|i| [one[i] + 0.4 * other[i], one[i] - 0.4 * other[i]])
        .collect();
    let heard = room(&played, from, rate, delay, drift);
    let out = clean(&heard, rate, &played, from, late, drift);
    (
        decibels(&heard[3 * rate as usize..]),
        decibels(&out[3 * RATE as usize..]),
    )
}

#[test]
fn what_the_mac_plays_is_taken_out() {
    for (what, rate, from, delay, late, drift) in [
        ("the same rate", 48_000.0, 48_000.0, 0.02, 0.01, 0.0),
        ("another rate", 48_000.0, 44_100.0, 0.02, 0.01, 0.0),
        ("a slow microphone", 16_000.0, 48_000.0, 0.02, 0.01, 0.0),
        ("speakers far behind", 48_000.0, 48_000.0, 0.25, 0.01, 0.0),
        ("the sound known late", 48_000.0, 48_000.0, 0.005, 0.12, 0.0),
        ("clocks that drift", 48_000.0, 48_000.0, 0.02, 0.01, 0.000_1),
    ] {
        let (before, after) = left(rate, from, delay, late, drift);
        assert!(
            after < before - 10.0,
            "{what}: {before:.1} dB to {after:.1} dB"
        );
    }
}
#[test]
fn the_voice_of_the_user_stays() {
    let rate = 48_000.0;
    let one = speech(7, 48_000, 8.0);
    let played: Vec<[f32; 2]> = one.iter().map(|x| [*x, *x]).collect();
    let mut heard = room(&played, rate, rate, 0.02, 0.0);
    let voice = speech(1234, 48_000, 2.0);
    for (i, sample) in voice.iter().enumerate() {
        heard[5 * 48_000 + i] += sample * 0.5;
    }
    let out = clean(&heard, rate, &played, rate, 0.01, 0.0);
    let during = decibels(&out[5 * RATE as usize..7 * RATE as usize]);
    let voice = decibels(&voice) - 6.0;
    assert!(
        (during - voice).abs() < 2.5,
        "{voice:.1} dB became {during:.1} dB"
    );
}
#[test]
fn nothing_is_lost_when_the_mac_starts_and_stops_to_play() {
    let mut cleaner = Cleaner::new(48_000.0);
    let heard = speech(5, 48_000, 6.0);
    let mut out = vec![];
    for (i, piece) in heard.chunks(480).enumerate() {
        let at = i as f64 / 100.0;
        cleaner.hear(piece, at);
        match i {
            200 => cleaner.start(48_000.0),
            400 => cleaner.stop(),
            _ => {}
        }
        // What it plays stays unknown, as when macOS sends nothing. The voice goes on.
        out.extend(cleaner.take());
        let behind = (i + 1) * RATE as usize / 100 - out.len();
        assert!(behind < RATE as usize * 2 / 5, "{behind} samples behind");
    }
    let wanted = 6 * RATE as usize;
    assert!(
        out.len().abs_diff(wanted) < RATE as usize / 50,
        "{}",
        out.len()
    );
    for second in 0..6 {
        let part = second * 48_000..(second + 1) * 48_000;
        let now =
            decibels(&out[second * RATE as usize..((second + 1) * RATE as usize).min(out.len())]);
        assert!(
            (now - decibels(&heard[part])).abs() < 3.0,
            "second {second}"
        );
    }
}
#[test]
fn a_pause_in_what_the_mac_plays_does_not_move_it() {
    let mut track = Track::new(1_000.0);
    track.push(&[[1.0, 1.0]; 100], 5.0);
    track.push(&[[2.0, 2.0]; 100], 5.1);
    let at = |track: &Track, time| track.at(time, 1)[0][0];
    assert_eq!((at(&track, 5.05), at(&track, 5.15)), (1.0, 2.0));
    // Nothing for a second. What came before is over.
    track.push(&[[3.0, 3.0]; 100], 6.2);
    assert_eq!(
        (at(&track, 5.15), at(&track, 6.0), at(&track, 6.25)),
        (0.0, 0.0, 3.0)
    );
    assert!(track.knows(6.3) && !track.knows(6.31));
}
