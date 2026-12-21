use ::scah::{Attribute, ElementId, ElementRef};
use ::scah_ffi::OwnedStore;

use napi::bindgen_prelude::*;
use napi::{Env, Error, Result, Status};
use napi_derive::napi;

use std::sync::Arc;

#[napi(object)]
/// A matched element as a plain object.
pub struct JsonElement<'a> {
    pub name: String,
    pub id: Option<String>,
    pub class: Option<String>,
    /// Own properties contain attributes. For dynamic keys, check ownership
    /// before indexing because this is an ordinary JavaScript object.
    #[napi(ts_type = "Partial<Record<string, string | null>>")]
    pub attributes: Object<'a>,
    pub inner_html: Option<String>,
    pub raw_text: Option<String>,
    pub text: Option<String>,
}

/// A matched element. Content fields are `null` when the query did not
/// save them.
#[napi(js_name = "Element")]
pub struct JsElement {
    pub(super) store: Arc<OwnedStore>,
    pub(super) id: ElementId,
}

#[napi]
impl JsElement {
    #[napi]
    /// This element as a plain object.
    pub fn to_json<'a>(&'a self, env: Env) -> Result<JsonElement<'a>> {
        let element = self.element().expect("The Element ID should be valid");

        let json = JsonElement {
            name: element.name().to_string(),
            id: element.id().map(|s| s.to_string()),
            class: element.class().map(|s| s.to_string()),
            attributes: self.attributes(env)?,
            inner_html: element.inner_html().map(|s| s.to_string()),
            raw_text: element.raw_text().map(|s| s.to_string()),
            text: element.text().map(|s| s.to_string()),
        };

        Ok(json)
    }

    #[napi(getter)]
    /// The tag name.
    pub fn name(&self) -> Option<&str> {
        self.element().map(|e| e.name())
    }

    #[napi(getter)]
    /// The `class` attribute, with character references decoded.
    pub fn class_name(&self) -> Option<&str> {
        self.element().and_then(|e| e.class())
    }

    #[napi(getter)]
    /// The `id` attribute, with character references decoded.
    pub fn id(&self) -> Option<&str> {
        self.element().and_then(|e| e.id())
    }

    #[napi]
    /// The value of the attribute named `key`, matched case-insensitively,
    /// decoded as a browser decodes it: `&amp;` reads as `&`, CR and CRLF as
    /// LF, and NUL as U+FFFD.
    pub fn get_attribute(&self, key: String) -> Option<&str> {
        self.element().and_then(|e| e.attribute(&key))
    }

    #[napi(getter, ts_return_type = "Partial<Record<string, string | null>>")]
    /// The attributes other than `id` and `class`, with character references
    /// decoded. A valueless attribute such as `disabled` maps to `null`.
    /// Missing attributes have no own property. Use `getAttribute` for
    /// dynamic names that might also be inherited from Object.prototype.
    pub fn attributes<'a>(&'a self, env: Env) -> Result<Object<'a>> {
        let mut object = Object::new(&env)?;
        let attributes = self.element().and_then(|e| e.attributes());

        if let Some(attrs) = attributes {
            for Attribute { key, value } in attrs {
                object.set(key, value)?
            }
        }
        Ok(object)
    }

    #[napi(getter)]
    /// The markup inside the element.
    pub fn inner_html(&self) -> Option<&str> {
        self.element().and_then(|e| e.inner_html())
    }

    #[napi(getter)]
    /// The source text of the element's descendants, with markup removed.
    pub fn raw_text(&self) -> Option<&str> {
        self.element().and_then(|e| e.raw_text())
    }

    #[napi(getter)]
    /// Normalized, readable text.
    pub fn text(&self) -> Option<&str> {
        self.element().and_then(|e| e.text())
    }

    #[napi(getter)]
    /// Deprecated compatibility alias for `text`.
    pub fn text_content(&self) -> Option<&str> {
        self.text()
    }

    #[napi]
    /// This element's matches for the child query `query`: an empty array
    /// when it matched nothing under this element. Throws if `query` is not
    /// one of the child queries of this element's query.
    pub fn get(&self, query: String) -> Result<Vec<JsElement>> {
        let Some(children) = self.store.store().child_results(self.id, &query) else {
            return Err(Error::new(
                Status::GenericFailure,
                format!("`{query}` is not a child query of this Element's query"),
            ));
        };
        Ok(elements(&self.store, children))
    }
}

impl JsElement {
    fn element(&self) -> Option<ElementRef<'_, '_, '_>> {
        self.store.store().element(self.id)
    }
}

pub(super) fn elements(store: &Arc<OwnedStore>, ids: &[ElementId]) -> Vec<JsElement> {
    ids.iter()
        .map(|&id| JsElement {
            store: store.clone(),
            id,
        })
        .collect()
}
