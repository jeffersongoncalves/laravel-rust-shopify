//! Shopify Admin API client for Laravel for Rust.
//!
//! Register [`ShopifyServiceProvider`], then take `Inject<Shopify>` in handlers:
//! `shopify.products().list(50, json!({})).await?`.

use std::fmt;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::client::{self, PendingRequest};
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

/// Package config, read from `SHOPIFY_*` env vars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShopifyConfig {
    /// `my-store`, `my-store.myshopify.com` or the admin URL. `SHOPIFY_SHOP_DOMAIN`.
    pub shop_domain: Option<String>,
    /// Sent as `X-Shopify-Access-Token`. `SHOPIFY_ACCESS_TOKEN`.
    pub access_token: Option<String>,
    /// `SHOPIFY_API_VERSION`, default `2024-01`.
    pub api_version: String,
    /// Overrides the URL built from the domain (e.g. a mock server). `SHOPIFY_BASE_URL`.
    pub base_url: Option<String>,
    /// Seconds. `SHOPIFY_TIMEOUT`, default 30.
    pub timeout: i64,
}

impl Default for ShopifyConfig {
    fn default() -> Self {
        Self {
            shop_domain: None,
            access_token: None,
            api_version: "2024-01".into(),
            base_url: None,
            timeout: 30,
        }
    }
}

/// A failed call: missing config, a non-2xx answer, GraphQL `errors`, or a transport failure.
#[derive(Debug)]
pub enum ShopifyError {
    Config(&'static str),
    Api { status: u16, message: String },
    Http(client::Error),
}

impl fmt::Display for ShopifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) => f.write_str(message),
            Self::Api { status, message } => write!(f, "Shopify API error ({status}): {message}"),
            Self::Http(error) => write!(f, "Shopify request failed: {error}"),
        }
    }
}

impl std::error::Error for ShopifyError {}

pub type Result<T> = std::result::Result<T, ShopifyError>;

/// Thin client for the Shopify Admin API (REST + GraphQL).
#[derive(Debug, Clone, Default)]
pub struct Shopify {
    config: ShopifyConfig,
}

impl Shopify {
    #[must_use]
    pub fn new(config: ShopifyConfig) -> Self {
        Self { config }
    }

    /// The bare myshopify host, whatever form the domain was configured in.
    ///
    /// # Errors
    ///
    /// When no shop domain is configured.
    pub fn shop_domain(&self) -> Result<String> {
        let domain = self
            .config
            .shop_domain
            .as_deref()
            .map(str::trim)
            .filter(|domain| !domain.is_empty())
            .ok_or(ShopifyError::Config(
                "shopify shop_domain is not configured.",
            ))?;
        let domain = domain
            .strip_prefix("https://")
            .or_else(|| domain.strip_prefix("http://"))
            .unwrap_or(domain);
        let host = domain.split('/').next().unwrap_or(domain);
        Ok(if host.contains('.') {
            host.to_owned()
        } else {
            format!("{host}.myshopify.com")
        })
    }

    /// The API root, e.g. `https://my-store.myshopify.com/admin/api/2024-01`.
    ///
    /// # Errors
    ///
    /// When neither a base URL nor a shop domain is configured.
    pub fn base_url(&self) -> Result<String> {
        if let Some(base) = self
            .config
            .base_url
            .as_deref()
            .filter(|base| !base.is_empty())
        {
            return Ok(base.trim_end_matches('/').to_owned());
        }
        Ok(format!(
            "https://{}/admin/api/{}",
            self.shop_domain()?,
            self.config.api_version
        ))
    }

    fn http(&self) -> Result<PendingRequest> {
        let token = self
            .config
            .access_token
            .as_deref()
            .filter(|token| !token.is_empty())
            .ok_or(ShopifyError::Config(
                "shopify access_token is not configured.",
            ))?;
        Ok(PendingRequest::new()
            .base_url(self.base_url()?)
            .timeout(self.config.timeout.seconds())
            .accept_json()
            .header("X-Shopify-Access-Token", token))
    }

    /// Every REST endpoint is a `.json` resource.
    fn path(uri: &str) -> String {
        let uri = format!("/{}", uri.trim_start_matches('/'));
        if uri.contains(".json") {
            uri
        } else {
            format!("{uri}.json")
        }
    }

    async fn send(request: PendingRequest) -> Result<Value> {
        let response = request.send().await.map_err(ShopifyError::Http)?;
        let body: Value = response.json().unwrap_or(Value::Null);
        if response.failed() {
            return Err(ShopifyError::Api {
                status: response.status().as_u16(),
                message: error_message(&body, &response.text()),
            });
        }
        Ok(if body.is_null() { json!({}) } else { body })
    }

    /// `GET` with query parameters (a JSON object; other values are ignored).
    ///
    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn get(&self, uri: &str, query: Value) -> Result<Value> {
        let request = self.http()?.get(Self::path(uri));
        Self::send(match query {
            Value::Object(map) if !map.is_empty() => request.query(map),
            _ => request,
        })
        .await
    }

    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn post(&self, uri: &str, body: Value) -> Result<Value> {
        Self::send(self.http()?.post(Self::path(uri)).json(body)).await
    }

    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn put(&self, uri: &str, body: Value) -> Result<Value> {
        Self::send(self.http()?.put(Self::path(uri)).json(body)).await
    }

    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn delete(&self, uri: &str) -> Result<Value> {
        Self::send(self.http()?.delete(Self::path(uri))).await
    }

    /// Run a GraphQL Admin API query and return its `data`. Shopify answers failed GraphQL
    /// calls with HTTP 200 and an `errors` array, which becomes an error here.
    ///
    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let mut payload = json!({ "query": query });
        if variables.as_object().is_some_and(|vars| !vars.is_empty()) {
            payload["variables"] = variables;
        }
        let response = self.post("/graphql.json", payload).await?;
        if let Some(errors) = response["errors"]
            .as_array()
            .filter(|errors| !errors.is_empty())
        {
            let messages: Vec<&str> = errors
                .iter()
                .filter_map(|error| error["message"].as_str().or_else(|| error.as_str()))
                .collect();
            return Err(ShopifyError::Api {
                status: 200,
                message: if messages.is_empty() {
                    "The Shopify GraphQL request returned errors.".into()
                } else {
                    messages.join(", ")
                },
            });
        }
        Ok(response.get("data").cloned().unwrap_or_else(|| json!({})))
    }

    #[must_use]
    pub fn shop(&self) -> Shop<'_> {
        Shop(self)
    }

    #[must_use]
    pub fn products(&self) -> Products<'_> {
        Products(self)
    }

    #[must_use]
    pub fn orders(&self) -> Orders<'_> {
        Orders(self)
    }

    #[must_use]
    pub fn customers(&self) -> Customers<'_> {
        Customers(self)
    }

    #[must_use]
    pub fn webhooks(&self) -> Webhooks<'_> {
        Webhooks(self)
    }
}

/// Merge `extra` (a JSON object) over `base`.
fn merged(base: Value, extra: Value) -> Value {
    let mut map: Map<String, Value> = base.as_object().cloned().unwrap_or_default();
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            map.entry(key).or_insert(value);
        }
    }
    Value::Object(map)
}

fn error_message(body: &Value, raw: &str) -> String {
    let errors = body.get("errors").or_else(|| body.get("error"));
    match errors {
        Some(Value::String(message)) if !message.is_empty() => message.clone(),
        // Field validation: {"errors": {"title": ["can't be blank"]}}
        Some(Value::Object(fields)) => fields
            .iter()
            .flat_map(|(field, messages)| {
                let list = messages
                    .as_array()
                    .cloned()
                    .unwrap_or_else(|| vec![messages.clone()]);
                list.into_iter().map(move |m| {
                    format!(
                        "{field}: {}",
                        m.as_str().map_or_else(|| m.to_string(), str::to_owned)
                    )
                })
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::Array(list)) => list
            .iter()
            .map(|m| m.as_str().map_or_else(|| m.to_string(), str::to_owned))
            .collect::<Vec<_>>()
            .join(", "),
        _ if !raw.is_empty() => raw.to_owned(),
        _ => "Shopify API request failed.".into(),
    }
}

/// The store record — also the cheapest call to verify a token.
pub struct Shop<'a>(&'a Shopify);

impl Shop<'_> {
    /// # Errors
    ///
    /// See [`ShopifyError`].
    pub async fn get(&self) -> Result<Value> {
        self.0.get("/shop", Value::Null).await
    }
}

/// Product endpoints. Filters and attributes pass straight through to Shopify.
pub struct Products<'a>(&'a Shopify);

#[allow(clippy::missing_errors_doc)]
impl Products<'_> {
    pub async fn list(&self, limit: u32, filters: Value) -> Result<Value> {
        self.0
            .get("/products", merged(json!({ "limit": limit }), filters))
            .await
    }
    pub async fn get(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.get(&format!("/products/{id}"), Value::Null).await
    }
    pub async fn count(&self) -> Result<Value> {
        self.0.get("/products/count", Value::Null).await
    }
    pub async fn create(&self, attributes: Value) -> Result<Value> {
        self.0
            .post("/products", json!({ "product": attributes }))
            .await
    }
    pub async fn update(&self, id: impl fmt::Display, attributes: Value) -> Result<Value> {
        let body = merged(json!({ "id": id.to_string() }), attributes);
        self.0
            .put(&format!("/products/{id}"), json!({ "product": body }))
            .await
    }
    pub async fn delete(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.delete(&format!("/products/{id}")).await
    }
    pub async fn variants(&self, id: impl fmt::Display, filters: Value) -> Result<Value> {
        self.0
            .get(&format!("/products/{id}/variants"), filters)
            .await
    }
}

/// Order endpoints. `list` asks for `status=any` (Shopify's default is `open`).
pub struct Orders<'a>(&'a Shopify);

#[allow(clippy::missing_errors_doc)]
impl Orders<'_> {
    pub async fn list(&self, limit: u32, status: &str, filters: Value) -> Result<Value> {
        self.0
            .get(
                "/orders",
                merged(json!({ "limit": limit, "status": status }), filters),
            )
            .await
    }
    pub async fn get(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.get(&format!("/orders/{id}"), Value::Null).await
    }
    pub async fn count(&self, filters: Value) -> Result<Value> {
        self.0
            .get("/orders/count", merged(json!({ "status": "any" }), filters))
            .await
    }
    pub async fn close(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.post(&format!("/orders/{id}/close"), json!({})).await
    }
    pub async fn open(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.post(&format!("/orders/{id}/open"), json!({})).await
    }
    pub async fn cancel(&self, id: impl fmt::Display, attributes: Value) -> Result<Value> {
        self.0
            .post(
                &format!("/orders/{id}/cancel"),
                merged(json!({}), attributes),
            )
            .await
    }
    pub async fn fulfillments(&self, id: impl fmt::Display) -> Result<Value> {
        self.0
            .get(&format!("/orders/{id}/fulfillments"), Value::Null)
            .await
    }
}

/// Customer endpoints.
pub struct Customers<'a>(&'a Shopify);

#[allow(clippy::missing_errors_doc)]
impl Customers<'_> {
    pub async fn list(&self, limit: u32, filters: Value) -> Result<Value> {
        self.0
            .get("/customers", merged(json!({ "limit": limit }), filters))
            .await
    }
    pub async fn get(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.get(&format!("/customers/{id}"), Value::Null).await
    }
    pub async fn search(&self, query: &str, limit: u32) -> Result<Value> {
        self.0
            .get(
                "/customers/search",
                json!({ "query": query, "limit": limit }),
            )
            .await
    }
    pub async fn count(&self) -> Result<Value> {
        self.0.get("/customers/count", Value::Null).await
    }
    pub async fn create(&self, attributes: Value) -> Result<Value> {
        self.0
            .post("/customers", json!({ "customer": attributes }))
            .await
    }
    pub async fn update(&self, id: impl fmt::Display, attributes: Value) -> Result<Value> {
        let body = merged(json!({ "id": id.to_string() }), attributes);
        self.0
            .put(&format!("/customers/{id}"), json!({ "customer": body }))
            .await
    }
    pub async fn delete(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.delete(&format!("/customers/{id}")).await
    }
    pub async fn orders(&self, id: impl fmt::Display) -> Result<Value> {
        self.0
            .get(&format!("/customers/{id}/orders"), Value::Null)
            .await
    }
}

/// Webhook subscription endpoints.
pub struct Webhooks<'a>(&'a Shopify);

#[allow(clippy::missing_errors_doc)]
impl Webhooks<'_> {
    pub async fn list(&self, filters: Value) -> Result<Value> {
        self.0.get("/webhooks", filters).await
    }
    pub async fn get(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.get(&format!("/webhooks/{id}"), Value::Null).await
    }
    pub async fn create(&self, topic: &str, address: &str, attributes: Value) -> Result<Value> {
        let webhook = merged(
            json!({ "topic": topic, "address": address, "format": "json" }),
            attributes,
        );
        self.0
            .post("/webhooks", json!({ "webhook": webhook }))
            .await
    }
    pub async fn delete(&self, id: impl fmt::Display) -> Result<Value> {
        self.0.delete(&format!("/webhooks/{id}")).await
    }
}

/// Reads `SHOPIFY_*` env vars and registers a shared [`Shopify`] client.
pub struct ShopifyServiceProvider;

impl ServiceProvider for ShopifyServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let defaults = ShopifyConfig::default();
        config.set(ShopifyConfig {
            shop_domain: env.get("SHOPIFY_SHOP_DOMAIN"),
            access_token: env.get("SHOPIFY_ACCESS_TOKEN"),
            api_version: env
                .get("SHOPIFY_API_VERSION")
                .unwrap_or(defaults.api_version),
            base_url: env.get("SHOPIFY_BASE_URL"),
            timeout: env.get("SHOPIFY_TIMEOUT").unwrap_or(defaults.timeout),
        });
    }

    fn register(&self, app: &mut Registrar) {
        let config = app.config().section::<ShopifyConfig>().clone();
        app.instance(Shopify::new(config));
    }
}
