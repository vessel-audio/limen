use crate::{Band, Equalizer, FREQUENCIES, GAINS, QS, Shape, response_db, starting_bands};

const RATE: f32 = 48_000.;
/// What a routing graph hands a node at a time.
const BLOCK: usize = 480;

fn band(shape: Shape, frequency: f32, gain_db: f32, q: f32) -> Band {
    Band {
        shape,
        frequency,
        gain_db,
        q,
        enabled: true,
    }
}

/// Something that is not silence and not a tone: a fixed xorshift sequence
/// in [-0.5, 0.5].
fn noise(frames: usize) -> Vec<f32> {
    std::iter::successors(Some(0x2545_f491_u32), |state| {
        let state = state ^ (state << 13);
        let state = state ^ (state >> 17);
        Some(state ^ (state << 5))
    })
    .take(frames)
    .map(|state| (state as f32 / u32::MAX as f32) - 0.5)
    .collect()
}

/// `input` through `equalizer` a block at a time, as a graph runs it.
fn run(equalizer: &mut Equalizer, input: &[f32]) -> Vec<f32> {
    let mut output = vec![0.; input.len()];
    input
        .chunks(BLOCK)
        .zip(output.chunks_mut(BLOCK))
        .for_each(|(input, output)| equalizer.process(input, output));
    output
}

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

#[test]
fn flat_and_disabled_bands_pass_the_signal_on_exactly() {
    let mut bands = starting_bands();
    bands.push(Band {
        enabled: false,
        ..band(Shape::LowCut, 2_000., 0., 4.)
    });
    let input = noise(BLOCK * 10);
    assert_eq!(run(&mut Equalizer::new(&bands, RATE), &input), input);
}

#[test]
fn a_tone_is_changed_by_what_the_response_says() {
    let bands = [
        band(Shape::LowCut, 80., 0., 0.71),
        band(Shape::LowShelf, 200., -3., 0.71),
        band(Shape::Bell, 1_000., 6., 1.4),
        band(Shape::Notch, 3_000., 0., 6.),
        band(Shape::HighShelf, 6_000., 4., 0.71),
        band(Shape::HighCut, 15_000., 0., 0.71),
    ];
    for frequency in [40., 150., 1_000., 2_500., 8_000., 18_000.] {
        let tone = (0..RATE as usize)
            .map(|frame| (2. * std::f32::consts::PI * frequency * frame as f32 / RATE).sin() * 0.25)
            .collect::<Vec<_>>();
        let output = run(&mut Equalizer::new(&bands, RATE), &tone);
        // Measured over the second half, once the filters have settled.
        let half = tone.len() / 2;
        let measured = 20. * (rms(&output[half..]) / rms(&tone[half..])).log10();
        let expected = f64::from(response_db(&bands, frequency, RATE));
        assert!(
            (measured - expected).abs() < 0.05,
            "at {frequency} Hz: measured {measured:.3} dB, response says {expected:.3} dB"
        );
    }
}

#[test]
fn a_cut_with_a_butterworth_q_is_3_db_down_at_its_frequency() {
    let q = std::f32::consts::FRAC_1_SQRT_2;
    for shape in [Shape::LowCut, Shape::HighCut] {
        let response = response_db(&[band(shape, 1_000., 0., q)], 1_000., RATE);
        assert!((response + 3.01).abs() < 0.01, "{shape:?}: {response} dB");
    }
}

#[test]
fn bands_at_the_ends_of_their_ranges_stay_stable() {
    let shapes = [
        Shape::LowCut,
        Shape::LowShelf,
        Shape::Bell,
        Shape::Notch,
        Shape::HighShelf,
        Shape::HighCut,
    ];
    let mut input = noise(RATE as usize);
    input[0] = 1.;
    for shape in shapes {
        for frequency in [*FREQUENCIES.start(), *FREQUENCIES.end(), RATE] {
            for q in [*QS.start(), *QS.end()] {
                for gain_db in [*GAINS.start(), *GAINS.end()] {
                    let bands = [band(shape, frequency, gain_db, q)];
                    let output = run(&mut Equalizer::new(&bands, RATE), &input);
                    let peak = output.iter().fold(0f32, |peak, s| peak.max(s.abs()));
                    assert!(
                        peak.is_finite() && peak < 1_000.,
                        "{shape:?} at {frequency} Hz, Q {q}, {gain_db} dB peaked at {peak}"
                    );
                }
            }
        }
    }
}
