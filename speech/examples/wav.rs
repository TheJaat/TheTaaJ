//! Writes what the synthesizer says to a WAV file, to hear it on the
//! host: `cargo run --example wav -- out.wav "text to say" [rate]`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: wav OUT.wav TEXT [RATE]");
    let text = args.get(2).map(String::as_str).unwrap_or("Hello from TheTaaJ.");
    let rate = args.get(3).and_then(|r| r.parse().ok()).unwrap_or(130);
    let sample_rate = 22050u32;
    let samples = speech::speak(text, &speech::Voice { rate, ..Default::default() }, sample_rate);
    let mut out = Vec::new();
    let data = (samples.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).expect("writing the file");
}
