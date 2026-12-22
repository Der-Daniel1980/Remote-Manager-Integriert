//! `client/file_trait.rs` gibt Ordnerlisten als Wert der alten Oberfläche (Sciter) zurück. Wir rufen das nie auf; diese Hülle
//! erspart einen Patch in den RustDesk-Quellen.
pub struct Value;
impl Value {
    pub fn null() -> Self {
        Value
    }
    pub fn set_item(&mut self, _name: &str, _value: String) {}
}
