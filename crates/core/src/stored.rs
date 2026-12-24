//! When a stored document leaves a field out. A field that came with a later version is absent while it has
//! its default, so that documents without its feature keep their form.

/// For counts, as `skip_serializing_if`.
pub fn is_zero(n: &usize) -> bool {
    *n == 0
}
