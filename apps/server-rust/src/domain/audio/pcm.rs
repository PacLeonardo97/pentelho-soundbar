/// Applies a linear 0..=100% volume gain to signed 16-bit little-endian PCM samples.
pub fn apply_pcm_volume(pcm: &[u8], percent: u8) -> Vec<u8> {
    if percent >= 100 {
        return pcm.to_vec();
    }
    let gain = f64::from(percent.min(100)) / 100.0;
    let mut output = vec![0u8; pcm.len()];

    let (in_chunks, _) = pcm.as_chunks::<2>();
    let (out_chunks, _) = output.as_chunks_mut::<2>();
    for (in_chunk, out_chunk) in in_chunks.iter().zip(out_chunks.iter_mut()) {
        let sample = i16::from_le_bytes(*in_chunk);
        #[allow(clippy::cast_possible_truncation)]
        let scaled = (f64::from(sample) * gain)
            .round()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16;
        *out_chunk = scaled.to_le_bytes();
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_16bit_le_pcm_samples_accurately() {
        let mut pcm = Vec::new();
        pcm.extend_from_slice(&1000_i16.to_le_bytes());
        pcm.extend_from_slice(&(-2000_i16).to_le_bytes());

        assert_eq!(apply_pcm_volume(&pcm, 100), pcm);

        let half = apply_pcm_volume(&pcm, 50);
        assert_eq!(i16::from_le_bytes([half[0], half[1]]), 500);
        assert_eq!(i16::from_le_bytes([half[2], half[3]]), -1000);

        let muted = apply_pcm_volume(&pcm, 0);
        assert_eq!(muted, vec![0, 0, 0, 0]);
    }
}
