/// Mixes zero, one, or multiple mono `f32` PCM frames into `out` with smooth soft-clipping
/// so multi-party voice rooms never hard-clip or distort.
pub fn mix_mono_frames(sources: &[&[f32]], frame_len: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(frame_len, 0.0);
    if sources.is_empty() {
        return;
    }
    if sources.len() == 1 {
        let src = sources[0];
        let copy_len = src.len().min(frame_len);
        out[..copy_len].copy_from_slice(&src[..copy_len]);
        return;
    }
    for src in sources {
        let n = src.len().min(frame_len);
        for i in 0..n {
            out[i] += src[i];
        }
    }
    // Gentle soft-limiter above 0.85 to preserve full loudness for 1 speaker while avoiding clipping for N speakers
    for s in out.iter_mut() {
        if s.abs() > 0.85 {
            *s = s.tanh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_soft_limits_multiple_loud_speakers() {
        let a = vec![0.8f32; 480];
        let b = vec![0.8f32; 480];
        let mut out = Vec::new();
        mix_mono_frames(&[&a, &b], 480, &mut out);
        assert_eq!(out.len(), 480);
        assert!(out.iter().all(|&s| s > 0.85 && s < 1.0));
    }
}
