//! NF-H7 release-verification harness. Does exactly what every shipped binary does first thing in
//! `main`: `refuse_if_sslkeylogfile_set()?`. Run it in the release profile with and without
//! `SSLKEYLOGFILE` / `HM_DEV_TLS_KEYLOG_FILE` set; see docs/network-foundations/NF-H-VERIFICATION.md.
fn main() -> anyhow::Result<()> {
    holochain_moq_realtime::quic_transport::refuse_if_sslkeylogfile_set()?;
    println!("NFH7: started (profile debug_assertions={})", cfg!(debug_assertions));
    Ok(())
}
