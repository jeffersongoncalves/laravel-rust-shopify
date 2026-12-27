use laravel::Application;
use laravel::config::Env;
use laravel::http::client;
use laravel_rust_shopify::{Shopify, ShopifyConfig, ShopifyError, ShopifyServiceProvider};
use serde_json::{Value, json};

fn config(domain: &str) -> ShopifyConfig {
    ShopifyConfig {
        shop_domain: Some(domain.into()),
        access_token: Some("shpat_test".into()),
        ..ShopifyConfig::default()
    }
}

#[test]
fn normalises_the_shop_domain() {
    for domain in [
        "my-store",
        "my-store.myshopify.com",
        "https://my-store.myshopify.com/admin",
    ] {
        assert_eq!(
            Shopify::new(config(domain)).base_url().unwrap(),
            "https://my-store.myshopify.com/admin/api/2024-01"
        );
    }
    let custom = Shopify::new(ShopifyConfig {
        base_url: Some("http://mock.test/api/".into()),
        ..config("x")
    });
    assert_eq!(custom.base_url().unwrap(), "http://mock.test/api");
    assert!(matches!(
        Shopify::default().base_url(),
        Err(ShopifyError::Config(_))
    ));
}

#[tokio::test]
async fn sends_rest_calls_with_the_token_and_json_suffix() {
    let app = Application::configure()
        .replace_env(Env::default())
        .create();
    app.scope(async || {
        let http = client::fake().with(
            "my-store.myshopify.com/*",
            json!({ "products": [{ "id": 1 }] }),
        );
        let shopify = Shopify::new(config("my-store"));

        let products = shopify
            .products()
            .list(10, json!({ "vendor": "Acme" }))
            .await
            .unwrap();
        assert_eq!(products["products"][0]["id"], 1);

        http.assert_sent(|request| {
            request
                .url()
                .starts_with("https://my-store.myshopify.com/admin/api/2024-01/products.json?")
                && request.url().contains("limit=10")
                && request.url().contains("vendor=Acme")
                && request.header("x-shopify-access-token") == Some("shpat_test")
        });
    })
    .await;
}

#[tokio::test]
async fn maps_validation_and_graphql_errors() {
    let app = Application::configure()
        .replace_env(Env::default())
        .create();
    app.scope(async || {
        let _http = client::fake()
            .with(
                "*/products.json",
                client::response()
                    .status(422)
                    .json(json!({ "errors": { "title": ["can't be blank"] } })),
            )
            .with(
                "*/graphql.json",
                json!({ "errors": [{ "message": "Field 'x' doesn't exist" }] }),
            );
        let shopify = Shopify::new(config("my-store"));

        let Err(ShopifyError::Api { status, message }) = shopify.products().create(json!({})).await
        else {
            panic!("expected an API error");
        };
        assert_eq!((status, message.as_str()), (422, "title: can't be blank"));

        let Err(ShopifyError::Api { message, .. }) = shopify.graphql("{ x }", Value::Null).await
        else {
            panic!("expected a GraphQL error");
        };
        assert_eq!(message, "Field 'x' doesn't exist");
    })
    .await;
}

#[tokio::test]
async fn provider_reads_the_environment() {
    let env = Env::from_iter::<Vec<(String, String)>>(vec![
        ("SHOPIFY_SHOP_DOMAIN".into(), "acme".into()),
        ("SHOPIFY_API_VERSION".into(), "2025-01".into()),
    ]);
    let app = Application::configure()
        .replace_env(env)
        .with_providers(|providers| {
            providers.add(ShopifyServiceProvider);
        })
        .create();

    let shopify = app.resolve::<Shopify>().await;
    assert_eq!(
        shopify.base_url().unwrap(),
        "https://acme.myshopify.com/admin/api/2025-01"
    );
}
