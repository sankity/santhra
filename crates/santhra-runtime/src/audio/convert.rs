use super::SAMPLE_RATE;

#[allow(dead_code)] // shared by the Windows and Android backends; each target uses a subset
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    F32,
    I16,
}

/// Converts interleaved device samples to 16 kHz mono f32.
///
/// Device rates are fixed per stream (44.1 kHz or 48 kHz in practice), so a
/// linear resampler is enough; the phase is carried across packets to avoid
/// clicks at buffer boundaries.
pub struct Converter {
    #[cfg_attr(target_os = "android", allow(dead_code))]
    channels: usize,
    ratio: f64,
    #[cfg_attr(target_os = "android", allow(dead_code))]
    kind: Kind,
    pos: f64,
    prev: f32,
    seeded: bool,
}

impl Converter {
    pub fn new(rate: u32, channels: u16, kind: Kind) -> Self {
        let ratio = if rate == 0 {
            1.0
        } else {
            rate as f64 / SAMPLE_RATE as f64
        };
        Self {
            channels: channels.max(1) as usize,
            ratio,
            kind,
            // The first emitted sample is the first sample of this packet, at virtual index 1.
            pos: 1.0,
            prev: 0.0,
            seeded: false,
        }
    }

    #[allow(dead_code)] // used by the Windows backend
    pub fn push_zeros(&mut self, frames: usize) -> Vec<f32> {
        self.push_mono(&vec![0.0; frames])
    }

    #[cfg_attr(target_os = "android", allow(dead_code))]
    pub fn push(&mut self, bytes: &[u8]) -> Vec<f32> {
        let mono: Vec<f32> = match self.kind {
            Kind::F32 => bytes
                .as_chunks::<4>()
                .0
                .chunks(self.channels)
                .map(|frame| {
                    frame.iter().map(|b| f32::from_le_bytes(*b)).sum::<f32>() / frame.len() as f32
                })
                .collect(),
            Kind::I16 => bytes
                .as_chunks::<2>()
                .0
                .chunks(self.channels)
                .map(|frame| {
                    frame
                        .iter()
                        .map(|b| i16::from_le_bytes(*b) as f32)
                        .sum::<f32>()
                        / (frame.len() as f32 * 32768.0)
                })
                .collect(),
        };
        self.push_mono(&mono)
    }

    pub fn push_mono(&mut self, mono: &[f32]) -> Vec<f32> {
        if mono.is_empty() {
            return Vec::new();
        }
        if !self.seeded {
            self.seeded = true;
            self.prev = mono[0];
        }
        let mut out = Vec::with_capacity((mono.len() as f64 / self.ratio) as usize + 2);
        loop {
            let index = self.pos as usize;
            if index > mono.len() {
                break;
            }
            let fraction = (self.pos - index as f64) as f32;
            let (left, right) = match index {
                0 => (self.prev, mono[0]),
                index if index < mono.len() => (mono[index - 1], mono[index]),
                _ => (mono[mono.len() - 1], mono[mono.len() - 1]),
            };
            out.push(left + (right - left) * fraction);
            self.pos += self.ratio;
        }
        self.pos -= mono.len() as f64;
        self.prev = mono[mono.len() - 1];
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn i16_bytes(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn passthrough_at_16k_mono() {
        let mut converter = Converter::new(16_000, 1, Kind::F32);
        let input = [0.5, -0.5, 1.0, 0.0];
        assert_eq!(converter.push(&f32_bytes(&input)), input.to_vec());
    }

    #[test]
    fn downmixes_stereo_and_decimates_by_three() {
        let mut converter = Converter::new(48_000, 2, Kind::F32);
        let mut bytes = Vec::new();
        for _ in 0..300 {
            bytes.extend_from_slice(&f32_bytes(&[0.5, -0.5]));
        }
        let out = converter.push(&bytes);
        assert_eq!(out.len(), 100);
        assert!(out.iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn block_boundaries_do_not_click() {
        let mut converter = Converter::new(48_000, 1, Kind::F32);
        let mut samples = Vec::new();
        for block in 0..10 {
            let values: Vec<f32> = (0..48).map(|i| ((block * 48 + i) as f32) / 480.0).collect();
            samples.extend(converter.push(&f32_bytes(&values)));
        }
        assert!(
            samples.windows(2).all(|w| w[1] > w[0]),
            "a monotonic ramp must stay monotonic across packet boundaries"
        );
    }

    #[test]
    fn converts_44k1_i16() {
        let mut converter = Converter::new(44_100, 1, Kind::I16);
        let values: Vec<i16> = (0..4410).map(|i| (i % 1000) as i16).collect();
        let out = converter.push(&i16_bytes(&values));
        assert!((out.len() as i64 - 1600).abs() <= 2, "got {}", out.len());
    }

    #[test]
    fn silence_keeps_timeline() {
        let mut converter = Converter::new(48_000, 1, Kind::F32);
        assert_eq!(converter.push_zeros(480).len(), 160);
        assert_eq!(converter.push(&f32_bytes(&[0.9; 48])).len(), 16);
    }
}
