//! Prints the attribute reference for `docs/XML.md`, generated from the table the XML loader uses.
//!
//!     cargo run --example xml_reference --no-default-features
//!
//! Paste the output between the `BEGIN GENERATED REFERENCE` and `END GENERATED REFERENCE` markers in the document. A test
//! fails when the document and the loader disagree.

fn main() {
    print!("{}", pincel_core::markup::reference_markdown());
}
