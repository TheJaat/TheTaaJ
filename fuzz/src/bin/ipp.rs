//! IPP (mdns-1): a printer's answers (ipp/src/lib.rs) - anything on the
//! link can say it is a printer - and PWG Raster (ipp/src/raster.rs). A
//! message read is written and reads back the same.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    if let Ok((message, at)) = ipp::decode(data) {
        assert!(at <= data.len());
        let bytes = ipp::encode(&message);
        let (again, end) = ipp::decode(&bytes).expect("a message written from one read does not read back");
        assert_eq!(again, message);
        assert_eq!(end, bytes.len());
        let _ = message.ok();
        let _ = ipp::status_name(message.code);
    }
    if data.starts_with(ipp::raster::SYNC) {
        let _ = ipp::raster::read(data);
    }
});
