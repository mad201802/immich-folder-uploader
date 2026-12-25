//! Messages for the user. The frontend turns `code` into text (src/locales), so every
//! code used here needs an entry there. `detail` is technical and stays untranslated.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Msg {
    pub code: &'static str,
    pub detail: String,
}

impl Msg {
    pub fn new(code: &'static str, detail: impl ToString) -> Self {
        let detail = detail.to_string();
        Self { code, detail }
    }
}

impl From<&'static str> for Msg {
    fn from(code: &'static str) -> Self {
        Self::new(code, "")
    }
}

impl std::fmt::Display for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.detail.is_empty() {
            self.code
        } else {
            &self.detail
        })
    }
}
