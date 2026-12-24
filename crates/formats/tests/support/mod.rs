pub const SAMPLE: &[u8] = include_bytes!("../../../../examples/parallel-tracks.jplan");

pub fn sample() -> jacaplan_core::Session {
    jacaplan_formats::parse_native_session(SAMPLE).unwrap()
}
