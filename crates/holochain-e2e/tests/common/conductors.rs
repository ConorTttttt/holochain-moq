//! The only place the tests create Holochain conductors.
//!
//! Dropping a sweettest conductor waits neither for its shutdown nor for its
//! SQLite worker threads, so a test program can exit while they still close
//! their (SQLCipher, i.e. OpenSSL) databases. OpenSSL frees its state in an
//! `atexit` handler that assumes no other thread uses it any more; when one
//! does, the program dies after `test result: ok` with SIGSEGV or
//! "double free or corruption". Not registering that handler removes the race.

use holochain::sweettest::SweetConductorBatch;
use std::ffi::{c_int, c_void};

extern "C" {
    // From the OpenSSL that SQLCipher is linked with.
    fn OPENSSL_init_crypto(opts: u64, settings: *const c_void) -> c_int;
}

/// `OPENSSL_INIT_NO_ATEXIT` in `openssl/crypto.h`.
const OPENSSL_INIT_NO_ATEXIT: u64 = 0x0008_0000;

/// Must run before anything else uses OpenSSL: the first use decides, once per
/// process, whether the handler is registered.
pub fn disable_openssl_exit_cleanup() {
    // SAFETY: matches the C declaration; null settings are allowed, and OpenSSL
    // makes concurrent and repeated calls safe.
    let ok = unsafe { OPENSSL_init_crypto(OPENSSL_INIT_NO_ATEXIT, std::ptr::null()) };
    assert_eq!(ok, 1, "OpenSSL initialisation failed");
}

/// `n` conductors with sweettest's standard configuration.
pub async fn standard_conductors(n: usize) -> SweetConductorBatch {
    disable_openssl_exit_cleanup();
    SweetConductorBatch::standard(n).await
}

/// Runs this test again in child processes and asks OpenSSL, after its own exit
/// handler would have run, whether it has shut down. The child without the fix
/// shows that the check can fail.
#[cfg(target_os = "linux")]
pub fn assert_openssl_survives_exit(test_name: &str) {
    const CHILD: &str = "MOQ_OPENSSL_EXIT_CHILD";
    const STOPPED: c_int = 42;
    const LOAD_CRYPTO_STRINGS: u64 = 0x2; // OPENSSL_INIT_LOAD_CRYPTO_STRINGS

    extern "C" {
        fn atexit(handler: extern "C" fn()) -> c_int;
        fn _exit(status: c_int) -> !;
    }
    extern "C" fn check() {
        // SAFETY: plain C calls. OpenSSL returns 0 here once it has shut down.
        unsafe {
            if OPENSSL_init_crypto(OPENSSL_INIT_NO_ATEXIT, std::ptr::null()) == 0 {
                _exit(STOPPED);
            }
        }
    }

    if let Ok(mode) = std::env::var(CHILD) {
        // Handlers run in reverse order, so registering first means running last.
        assert_eq!(unsafe { atexit(check) }, 0);
        if mode == "fixed" {
            disable_openssl_exit_cleanup();
        }
        // An ordinary first use. With no option at all OpenSSL returns early.
        let ok = unsafe { OPENSSL_init_crypto(LOAD_CRYPTO_STRINGS, std::ptr::null()) };
        assert_eq!(ok, 1);
        return;
    }

    let exit_code = |mode: &str| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--test-threads=1"])
            .env(CHILD, mode)
            .status()
            .unwrap()
            .code()
    };
    assert_eq!(exit_code("default"), Some(STOPPED), "the check is blind");
    assert_eq!(exit_code("fixed"), Some(0), "OpenSSL shut down at exit");
}
