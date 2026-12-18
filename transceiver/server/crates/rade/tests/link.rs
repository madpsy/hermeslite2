//! The transmitter in one program with the server's own Opus (the opus crate's, built from its own copy of Opus): the
//! parts of Opus compiled here are renamed (c/opus_rename.h), so the two never meet in the link, and both work. Were
//! a symbol in both, this test wouldn't link with GNU ld (the Linux and Windows builds); Apple's linker only warns
//! ("duplicate symbol"), so look for that in a Mac build's output.

#[test]
fn with_the_servers_opus() {
    let mut enc = opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let pcm = vec![0.1f32; 960];
    let mut packet = [0u8; 400];
    assert!(enc.encode_float(&pcm, &mut packet).unwrap() > 0);

    let mut tx = rade::Tx::new(rade::Version::V1).unwrap();
    let mut out = Vec::new();
    tx.push(&vec![1000i16; tx.speech_per_frame()], &mut out);
    assert_eq!(out.len(), tx.frame_len());
}
