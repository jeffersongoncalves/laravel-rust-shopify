![Laravel Rust Shopify](banners/laravel-rust-shopify.png)

# Laravel Rust Shopify

[![Release](https://img.shields.io/github/v/release/jeffersongoncalves/laravel-rust-shopify?style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-shopify/releases)
[![Tests](https://img.shields.io/github/actions/workflow/status/jeffersongoncalves/laravel-rust-shopify/tests.yml?branch=main&label=tests&style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-shopify/actions/workflows/tests.yml)
[![License](https://img.shields.io/github/license/jeffersongoncalves/laravel-rust-shopify?style=flat-square)](LICENSE.md)

Shopify Admin API client (REST + GraphQL) for [Laravel for Rust](https://laravel.com/rust), built on the framework's HTTP client — so `laravel::http::client::fake()` works in your tests.

Rust port of [jeffersongoncalves/laravel-shopify](https://github.com/jeffersongoncalves/laravel-shopify).

> Laravel for Rust is in beta (0.x). This crate follows it and may break with it until 1.0.

## Installation

```toml
[dependencies]
laravel-rust-shopify = { git = "https://github.com/jeffersongoncalves/laravel-rust-shopify" }
```

```rust
Application::configure()
    .with_providers(|providers| {
        providers.add(laravel_rust_shopify::ShopifyServiceProvider);
    })
```

## Configuration

| Env | Default | Meaning |
|---|---|---|
| `SHOPIFY_SHOP_DOMAIN` | — | `my-store`, `my-store.myshopify.com` or the admin URL — all normalised |
| `SHOPIFY_ACCESS_TOKEN` | — | Sent as `X-Shopify-Access-Token` |
| `SHOPIFY_API_VERSION` | `2024-01` | Pin the version you tested against |
| `SHOPIFY_BASE_URL` | — | Overrides the built URL (e.g. a mock server) |
| `SHOPIFY_TIMEOUT` | `30` | Seconds |

## Usage

```rust
use laravel::container::Inject;
use laravel_rust_shopify::{Shopify, ShopifyError};
use serde_json::json;

async fn sync(shopify: Inject<Shopify>) -> Result<(), ShopifyError> {
    shopify.shop().get().await?;
    shopify.products().list(50, json!({ "vendor": "Acme" })).await?;
    shopify.products().create(json!({ "title": "Mug" })).await?;
    shopify.orders().list(50, "any", json!({})).await?;
    shopify.customers().search("email:ada@example.com", 10).await?;
    shopify.webhooks().create("orders/create", "https://example.com/hooks", json!({})).await?;

    // GraphQL: returns `data`; an `errors` array (sent with HTTP 200) becomes an error.
    shopify.graphql("{ shop { name } }", json!({})).await?;

    // Anything else: raw verbs (the `.json` suffix is added for you).
    shopify.get("/inventory_levels", json!({ "location_ids": "1" })).await?;
    Ok(())
}
```

Every call returns `serde_json::Value`. `ShopifyError` is `Config` (missing domain/token), `Api { status, message }` (non-2xx — field validation errors are flattened to `title: can't be blank`), or `Http` (transport failure).

## Testing

```bash
cargo test
```

## License

The MIT License (MIT). See [LICENSE](LICENSE.md).
