//! The bundled libarchive build of `libarchive2-sys` 0.2.0 references
//! BLAKE2 symbols (`blake2sp_*`) without linking libb2. On systems with
//! libb2, an additional link against `b2` is sufficient.
fn main() {
    println!("cargo:rustc-link-lib=b2");
}
