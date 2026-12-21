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
    assert!(samples.iter().all(|x| x.is_finite()));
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
    let mut cleaner = Cleaner::new(rate, None);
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
    let mut cleaner = Cleaner::new(48_000.0, None);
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
    let at = |track: &Track, time| track.at(time, 1, 1_000.0)[0][0];
    assert_eq!((at(&track, 5.05), at(&track, 5.15)), (1.0, 2.0));
    // Nothing for a second. What came before is over.
    track.push(&[[3.0, 3.0]; 100], 6.2);
    assert_eq!(
        (at(&track, 5.15), at(&track, 6.0), at(&track, 6.25)),
        (0.0, 0.0, 3.0)
    );
    assert!(track.knows(6.3) && !track.knows(6.31));
}

#[test]
fn sound_that_the_microphone_lost_is_silence_of_the_same_length() {
    for (playing, lost, kept) in [(true, 1.0, true), (false, 1.0, true), (true, 60.0, false)] {
        let mut cleaner = Cleaner::new(16_000.0, None);
        if playing {
            cleaner.start(48_000.0);
        }
        // Nothing of what the Mac plays comes, so a short piece waits for it.
        cleaner.hear(&speech(3, 16_000, 0.2), 10.0);
        let mut out = cleaner.take();
        cleaner.hear(&[0.0; 16_000], 10.2 + lost);
        out.extend(cleaner.take());
        assert!(cleaner.partial(), "{lost}");
        let until = cleaner.until().unwrap();
        assert!((until - 11.2 - lost).abs() < PATIENCE + 0.02, "{until}");
        if kept {
            let wanted = ((until - 10.0) * 16_000.0) as usize;
            assert!(out.len().abs_diff(wanted) < 200, "{} {wanted}", out.len());
            // The filters of the canceller fade out for a moment.
            let after = decibels(&out[4_000..]);
            assert!(after < -60.0, "{after} dB after {lost} seconds, {playing}");
        } else {
            assert!(out.len() <= 19_200, "{}", out.len());
            assert!(decibels(&out) < -60.0, "old sound came late");
        }
    }
}
#[test]
fn every_rate_gives_a_second_for_a_second() {
    for rate in [8_000.0, 11_025.0, 16_000.0, 22_050.0, 44_100.0, 48_000.0] {
        for from in [None, Some(48_000.0), Some(22_050.0)] {
            let mut cleaner = Cleaner::new(rate, None);
            if let Some(from) = from {
                cleaner.start(from);
            }
            let mut out = vec![];
            for i in 0..1_000 {
                let place = |i: usize| (i as f64 * rate / 100.0) as usize;
                let piece = vec![0.1; place(i + 1) - place(i)];
                cleaner.hear(&piece, 5.0 + place(i) as f64 / rate);
                out.extend(cleaner.take());
            }
            let wanted = ((cleaner.until().unwrap() - 5.0) * 16_000.0) as usize;
            assert!(wanted > 154_000, "{rate} {from:?}: {wanted}");
            assert!(
                out.len().abs_diff(wanted) < 32,
                "{rate} {from:?}: {} for {wanted}",
                out.len()
            );
        }
    }
}
#[test]
fn a_new_microphone_goes_on_where_the_last_one_ended() {
    let mut cleaner = Cleaner::new(16_000.0, Some(20.0));
    cleaner.hear(&[0.1; 1_600], 22.0);
    assert!(cleaner.take().len().abs_diff(33_600) < 2);
    assert!((cleaner.until().unwrap() - 22.1).abs() < 1e-3);
}

/// What comes of six seconds in which the microphone hears a steady loud sound and Conch speaks
/// from the second to the fourth. `plays` gives what the Mac plays at a time, if it is known.
fn while_conch_speaks(plays: Option<&dyn Fn(f64) -> Option<f32>>) -> Vec<f32> {
    let mut cleaner = Cleaner::new(16_000.0, None);
    if plays.is_some() {
        cleaner.start(48_000.0);
    }
    let heard = speech(31, 16_000, 6.0);
    let sound = speech(77, 48_000, 6.0);
    let mut out = vec![];
    for (i, piece) in heard.chunks(800).enumerate() {
        let at = i as f64 * 0.05;
        cleaner.hear(piece, 100.0 + at);
        if let Some(loud) = plays.and_then(|plays| plays(at)) {
            let first = (at * 48_000.0) as usize;
            let part: Vec<_> = sound[first..first + 2_400]
                .iter()
                .map(|x| [x * loud; 2])
                .collect();
            cleaner.play(&part, 100.0 + at);
        }
        let now = at + 0.05;
        cleaner.speaks((2.0..4.0).contains(&now), 100.0 + now);
        let before = cleaner.until().unwrap() - 100.0;
        let ready = cleaner.take();
        if !ready.is_empty() {
            let until = before + ready.len() as f64 / 16_000.0;
            let own = until > 2.0 && before < 4.2;
            assert!(!own || cleaner.partial(), "{before} to {until}");
            assert!(
                !cleaner.partial() || until > 1.9 && before < 4.4,
                "{before} to {until}"
            );
        }
        out.extend(ready);
    }
    out
}
fn part(out: &[f32], from: f64, to: f64) -> &[f32] {
    &out[(from * 16_000.0) as usize..(to * 16_000.0) as usize]
}
#[test]
fn conch_hears_nothing_of_itself_without_the_sound_of_the_mac() {
    let silent = |_: f64| Some(0.0f32);
    let stalled = |at: f64| (at < 2.0).then_some(1.0);
    let late = |at: f64| (at < 2.6).then_some(1.0);
    let turned = |at: f64| Some(if at < 1.9 { 1.0 } else { 0.0 });
    let none = |_: f64| None;
    for (what, plays, from) in [
        ("no sound of the Mac", None, 2.0),
        (
            "macOS gives silence",
            Some(&silent as &dyn Fn(f64) -> Option<f32>),
            2.0,
        ),
        ("the sound stopped to come", Some(&stalled), 2.0),
        ("it stopped while Conch spoke", Some(&late), 2.6),
        ("macOS gives silence now", Some(&turned), 2.0),
        ("the sound never came", Some(&none), 2.0),
    ] {
        let out = while_conch_speaks(plays);
        let own = part(&out, from, 4.25);
        assert!(own.iter().all(|x| *x == 0.0), "{what}: {}", decibels(own));
        // What the user says before and after it stays.
        for (from, to) in [(0.5, 1.9), (4.7, 5.6)] {
            let voice = decibels(part(&out, from, to));
            assert!(voice > -40.0, "{what}: {voice} at {from}");
        }
    }
}
#[test]
fn the_user_can_talk_over_conch_once_its_sound_is_known() {
    let playing = |_: f64| Some(1.0);
    let out = while_conch_speaks(Some(&playing));
    assert!(decibels(part(&out, 2.2, 3.8)) > -40.0);
    // Before Conch knows the room, its own voice would get through.
    let late = |at: f64| Some(if at < 2.0 { 0.0 } else { 1.0 });
    let out = while_conch_speaks(Some(&late));
    assert!(part(&out, 2.0, 3.0).iter().all(|x| *x == 0.0));
    assert!(decibels(part(&out, 3.8, 4.25)) > -40.0);
}
#[test]
fn nothing_is_left_of_the_voice_of_conch() {
    let rate = 48_000.0;
    let one = speech(7, 48_000, 6.0);
    let played: Vec<[f32; 2]> = one.iter().map(|x| [*x, *x]).collect();
    // Small speakers distort, and no canceller can compute that part of the echo.
    let loud: Vec<[f32; 2]> = one.iter().map(|x| [(x * 8.0).tanh() / 8.0; 2]).collect();
    let heard = room(&loud, rate, rate, 0.02, 0.0);
    let left = |own: bool| {
        let mut cleaner = Cleaner::new(rate, None);
        cleaner.start(rate);
        let mut out = vec![];
        for (i, (heard, played)) in heard.chunks(480).zip(played.chunks(480)).enumerate() {
            let at = 100.0 + i as f64 / 100.0;
            cleaner.hear(heard, at);
            cleaner.play(played, at);
            cleaner.speaks(own && i > 200, at + 0.01);
            out.extend(cleaner.take());
        }
        decibels(part(&out, 3.0, 5.9))
    };
    let (conch, video) = (left(true), left(false));
    assert!(conch < video - 10.0, "{conch:.1} dB and {video:.1} dB");
}
#[test]
fn conch_does_not_hear_itself_after_the_microphone_stalled() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    let heard = speech(31, 16_000, 5.0);
    let mut out = vec![];
    for (i, piece) in heard.chunks(800).enumerate() {
        let at = i as f64 * 0.05;
        // Between 2.0 and 3.8 nothing comes. Conch speaks until 2.5.
        let now = 100.0
            + if (2.0..3.8).contains(&at) {
                3.8
            } else {
                at + 0.05
            };
        if at == 2.0 {
            for look in 0..36 {
                cleaner.speaks(look < 10, 102.0 + look as f64 * 0.05);
            }
        }
        cleaner.hear(piece, 100.0 + at);
        cleaner.speaks(false, now);
        if now != 103.8 || at > 3.7 {
            out.extend(cleaner.take());
        }
    }
    assert!(part(&out, 2.01, 2.75).iter().all(|x| *x == 0.0));
    assert!(decibels(part(&out, 3.0, 5.0)) > -40.0);
}
#[test]
fn what_still_waits_comes_when_the_microphone_is_turned_off() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    cleaner.start(48_000.0);
    cleaner.hear(&speech(3, 16_000, 0.2), 10.0);
    assert!(cleaner.take().is_empty());
    assert_eq!(cleaner.rest().len(), 3_200);
}
#[test]
fn sound_from_before_what_is_known_of_the_mac_is_not_trusted() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    cleaner.start(48_000.0);
    let heard = speech(31, 16_000, 6.0);
    let played = speech(77, 48_000, 6.0);
    let mut out = vec![];
    // Conch speaks from the first second on. From the third to the fifth nothing is read.
    for (i, (heard, played)) in heard.chunks(800).zip(played.chunks(2_400)).enumerate() {
        let at = i as f64 * 0.05;
        let played: Vec<_> = played.iter().map(|x| [*x; 2]).collect();
        cleaner.play(&played, 100.0 + at);
        cleaner.hear(heard, 100.0 + at);
        cleaner.speaks(at > 1.0, 100.05 + at);
        if !(3.0..4.9).contains(&at) {
            out.extend(cleaner.take());
        }
    }
    let heard = |from, to| part(&out, from, to).iter().any(|x| *x != 0.0);
    assert!(heard(2.6, 2.9));
    // Only the last second of what the Mac played is kept.
    let unknown = part(&out, 3.05, 3.8);
    assert!(unknown.iter().all(|x| *x == 0.0), "{}", decibels(unknown));
    assert!(heard(5.0, 5.8));
}
#[test]
fn only_what_the_microphone_lost_is_missing() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    let mut partial = vec![];
    for at in [10.0, 10.1, 10.2, 10.7, 10.8] {
        cleaner.hear(&[0.1; 1_600], at);
        cleaner.take();
        partial.push(cleaner.partial());
    }
    assert_eq!(partial, [false, false, false, true, false]);
}
#[test]
fn a_microphone_that_takes_over_repeats_and_skips_nothing() {
    let sound = |from: f64| -> Vec<f32> {
        let at = |i: usize| (from + i as f64 / 16_000.0) * 440.0 * std::f64::consts::TAU;
        (0..1600).map(|i| 0.1 * at(i).sin() as f32).collect()
    };
    let mut cleaner = Cleaner::new(16_000.0, None);
    cleaner.hear(&sound(20.0), 20.0);
    let first = cleaner.rest();
    // It heard the last 40 ms too.
    let mut cleaner = cleaner.follow(16_000.0);
    cleaner.hear(&sound(20.06), 20.06);
    cleaner.hear(&sound(20.16), 20.16);
    let second = cleaner.rest();
    assert!(!cleaner.partial());
    assert_eq!(first.len() + second.len(), 1600 + 960 + 1600);
    for (i, (got, want)) in second.iter().zip(sound(20.1)).enumerate() {
        assert!((got - want).abs() < 1e-3, "{i}: {got} {want}");
    }
    // All of a piece can be known already.
    let mut cleaner = cleaner.follow(16_000.0);
    cleaner.hear(&sound(20.1), 20.1);
    cleaner.hear(&sound(20.26), 20.26);
    assert_eq!(cleaner.rest().len(), 1600);
}
#[test]
fn a_microphone_that_takes_over_does_not_hear_the_end_of_what_conch_said() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    cleaner.hear(&[0.1; 1600], 20.0);
    cleaner.speaks(false, 20.0);
    cleaner.speaks(true, 20.05);
    cleaner.speaks(false, 20.1);
    cleaner.rest();
    let mut cleaner = cleaner.follow(16_000.0);
    cleaner.hear(&[0.1; 1600], 20.1);
    assert!(cleaner.rest().iter().all(|sample| *sample == 0.0));
    assert!(cleaner.partial());
}
#[test]
fn what_the_last_microphone_lost_still_counts_for_the_one_that_takes_over() {
    let mut cleaner = Cleaner::new(16_000.0, None);
    cleaner.start(48_000.0);
    cleaner.hear(&[0.1; 1600], 20.0);
    // 405 ms are missing, and what comes then is too short for the canceller.
    cleaner.hear(&[0.1; 64], 20.505);
    cleaner.rest();
    assert!(!cleaner.partial());
    let mut cleaner = cleaner.follow(16_000.0);
    cleaner.hear(&[0.1; 1600], 20.509);
    cleaner.rest();
    assert!(cleaner.partial());
}
