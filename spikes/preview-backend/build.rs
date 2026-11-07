//! Der gebündelte libarchive-Build von `libarchive2-sys` 0.2.0 referenziert
//! BLAKE2-Symbole (`blake2sp_*`), ohne libb2 mitzulinken. Auf Systemen mit
//! libb2 genügt ein zusätzlicher Link gegen `b2`.
fn main() {
    println!("cargo:rustc-link-lib=b2");
}
