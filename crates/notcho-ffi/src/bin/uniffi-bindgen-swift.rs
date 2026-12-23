//! Generates the Swift bindings from the built library (`scripts/build-xcframework.sh`).

fn main() {
    uniffi::uniffi_bindgen_swift();
}
