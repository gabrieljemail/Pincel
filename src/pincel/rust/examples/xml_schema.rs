//! Prints the XML layout schema as JSON (what a visual editor builds its properties panel from).
//!
//!     cargo run --example xml_schema --no-default-features > schema.json

fn main() {
    print!("{}", pincel_core::markup::schema_json());
}
