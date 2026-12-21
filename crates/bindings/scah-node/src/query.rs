use ::scah::Save;
use ::scah::lazy::{LazyQuery, LazyQueryBuilder};
use ::scah_ffi::OwnedQuery;

use std::cell::RefCell;

use napi::bindgen_prelude::*;
use napi::{Env, JsValue, Result, Status};
use napi_derive::napi;

/// What to keep for each match of a query. Every field is optional; by
/// default only the element's name and attributes are kept.
#[napi(object, js_name = "Save")]
#[derive(Clone, Copy, Debug)]
pub struct JsSave {
    /// Keep the markup inside the element. Default `false`.
    pub inner_html: Option<bool>,
    /// Deprecated compatibility alias for `text`.
    pub text_content: Option<bool>,
    /// Keep the element's id, class, and other attributes. Default `true`.
    pub attributes: Option<bool>,
    /// Keep the source text of the element's descendants, with markup removed.
    /// Default `false`.
    pub raw_text: Option<bool>,
    /// Keep normalized, readable text: references decoded, hidden content
    /// skipped, and line breaks between blocks. Default `false`.
    pub text: Option<bool>,
}

impl JsSave {
    fn to_save(self) -> Save {
        let default = Save::none();
        Save {
            inner_html: self.inner_html.unwrap_or(default.inner_html),
            attributes: self.attributes.unwrap_or(default.attributes),
            raw_text: self.raw_text.unwrap_or(default.raw_text),
            text: self.text.or(self.text_content).unwrap_or(default.text),
        }
    }
}

fn save_or_none(save: Option<JsSave>) -> Save {
    save.map_or(Save::none(), JsSave::to_save)
}

/// A query being built. Add child queries with `all`, `first`, or `then`,
/// then call `build`.
#[napi(js_name = "QueryBuilder")]
pub struct JsQueryBuilder {
    builder: RefCell<LazyQueryBuilder<String>>,
}

#[napi]
impl JsQueryBuilder {
    #[napi(ts_return_type = "QueryBuilder")]
    /// Add a child query that keeps every match of `selector` inside each
    /// match of the last selector. Returns this builder.
    pub fn all(&self, selector: String, save: Option<JsSave>) -> &Self {
        self.builder
            .borrow_mut()
            .all_mut(selector, save_or_none(save));
        self
    }

    #[napi(ts_return_type = "QueryBuilder")]
    /// Add a child query that keeps the first match of `selector` inside each
    /// match of the last selector. Returns this builder.
    pub fn first(&self, selector: String, save: Option<JsSave>) -> &Self {
        self.builder
            .borrow_mut()
            .first_mut(selector, save_or_none(save));
        self
    }

    #[napi(
        ts_args_type = "callback: (factory: QueryFactory) => Array<QueryBuilder>",
        ts_return_type = "QueryBuilder"
    )]
    /// Add the child queries that `callback(factory)` returns. They match
    /// inside each match of the last selector; build them with `factory.all()`
    /// and `factory.first()`. Each child is copied as it is when `callback`
    /// returns, so returning this builder adds a copy of it. Returns this
    /// builder.
    pub fn then<'env>(
        &self,
        this: This<'env>,
        callback: Function<'env, JsQueryFactory, Vec<Unknown<'env>>>,
    ) -> ThenCall<'env> {
        ThenCall { this, callback }
    }

    #[napi(ts_return_type = "CompiledQuery")]
    /// Finish the query, ready to pass to `parse`.
    ///
    /// Throws if a selector is invalid or uses syntax scah cannot evaluate in
    /// one pass, such as `:has()` or `:last-child`.
    pub fn build(&self) -> Result<JsQuery> {
        let builder = self.builder.borrow().clone();
        let query =
            OwnedQuery::build(builder).map_err(|err| Error::from_reason(err.to_string()))?;
        Ok(JsQuery { query })
    }
}

impl JsQueryBuilder {
    fn new(builder: LazyQueryBuilder<String>) -> Self {
        JsQueryBuilder {
            builder: RefCell::new(builder),
        }
    }
}

// napi-rs reconstructs a Box for each method receiver. Calling JavaScript
// inside `then(&self)` would let a chained alias re-enter that wrapper while
// `self` is borrowed. N-API converts the return value synchronously *after*
// the method returns. Carry only JS handles across that boundary.
pub struct ThenCall<'env> {
    this: This<'env>,
    callback: Function<'env, JsQueryFactory, Vec<Unknown<'env>>>,
}

impl ToNapiValue for ThenCall<'_> {
    unsafe fn to_napi_value(env: sys::napi_env, call: Self) -> Result<sys::napi_value> {
        let env = Env::from_raw(env);
        let returned = call.callback.call(JsQueryFactory { _data: true })?;
        let children = returned
            .iter()
            .map(|value| copy_child(&env, value))
            .collect::<Result<Vec<_>>>()?;

        // Finish all JS calls and child snapshots before borrowing the receiver.
        let receiver: &JsQueryBuilder = FromNapiValue::from_unknown(call.this.to_unknown())?;
        receiver.builder.borrow_mut().then_mut(|_| children);
        Ok(call.this.raw())
    }
}

fn copy_child(env: &Env, value: &Unknown) -> Result<LazyQueryBuilder<String>> {
    let invalid = || {
        Error::new(
            Status::InvalidArg,
            "a `then` callback must return an array of QueryBuilder",
        )
    };
    if !JsQueryBuilder::instance_of(env, value)? {
        return Err(invalid());
    }
    // SAFETY: `value` is an instance of the QueryBuilder class, so it wraps a
    // `JsQueryBuilder`, unless its prototype was swapped onto another native
    // object; napi-rs trusts every method's `this` the same way. Borrowing
    // `&JsQueryBuilder` avoids `ClassInstance`'s `Box::leak(Box::from_raw)`
    // aliasing when a callback returns the receiver itself.
    let child: &JsQueryBuilder = unsafe { value.cast() }.map_err(|_| invalid())?;
    Ok(child.builder.borrow().clone())
}

/// Builds child queries inside a `then` callback.
#[napi(js_name = "QueryFactory")]
pub struct JsQueryFactory {
    // if their isn't any data in the struct, no object is created, thus the `.then` doesn't work
    _data: bool,
}

#[napi]
impl JsQueryFactory {
    #[napi]
    /// A child query that keeps every match of `selector`.
    pub fn all(&self, selector: String, save: Option<JsSave>) -> JsQueryBuilder {
        JsQueryBuilder::new(LazyQuery::all(selector, save_or_none(save)))
    }

    #[napi]
    /// A child query that keeps the first match of `selector`.
    pub fn first(&self, selector: String, save: Option<JsSave>) -> JsQueryBuilder {
        JsQueryBuilder::new(LazyQuery::first(selector, save_or_none(save)))
    }
}

#[napi(js_name = "CompiledQuery")]
#[derive(Clone)]
/// A built query, ready to pass to `parse`. It can be reused across
/// documents.
pub struct JsQuery {
    pub(crate) query: OwnedQuery,
}

/// Entry point for building queries.
#[napi(js_name = "Query")]
pub struct JsQueryStatic;

#[napi]
impl JsQueryStatic {
    #[napi]
    /// Start a query that keeps every element matching `selector`.
    pub fn all(selector: String, save: Option<JsSave>) -> JsQueryBuilder {
        JsQueryBuilder::new(LazyQuery::all(selector, save_or_none(save)))
    }

    #[napi]
    /// Start a query that keeps the first element matching `selector`.
    pub fn first(selector: String, save: Option<JsSave>) -> JsQueryBuilder {
        JsQueryBuilder::new(LazyQuery::first(selector, save_or_none(save)))
    }
}
