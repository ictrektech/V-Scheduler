use reqwest::{Client, Method, header::HeaderMap};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) struct Api<'a> {
    pub(crate) client: &'a Client,
    pub(crate) base: &'a str,
    pub(crate) auth: &'a str,
}

impl Api<'_> {
    pub(crate) async fn request(
        self,
        method: Method,
        path: &str,
        body: Option<Value>,
        key: Option<&str>,
    ) -> reqwest::Response {
        let mut request = self
            .client
            .request(method.clone(), format!("{}{path}", self.base));
        if !self.auth.is_empty() {
            request = request.bearer_auth(self.auth);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        request
            .send()
            .await
            .unwrap_or_else(|_| panic!("{method} {path} failed"))
    }
    pub(crate) async fn check(
        self,
        method: Method,
        path: &str,
        body: Option<Value>,
        status: u16,
        key: Option<&str>,
    ) -> (Value, HeaderMap) {
        let response = self.request(method.clone(), path, body, key).await;
        let observed = response.status().as_u16();
        let headers = response.headers().clone();
        let value = response.json::<Value>().await.unwrap_or(Value::Null);
        assert_eq!(
            observed,
            status,
            "{method} {path} · {}",
            value["code"].as_str().unwrap_or("")
        );
        (value, headers)
    }
    pub(crate) async fn get(self, path: &str) -> Value {
        self.check(Method::GET, path, None, 200, None).await.0["data"].clone()
    }
    pub(crate) async fn post(self, path: &str, body: Value, status: u16) -> Value {
        self.check(Method::POST, path, Some(body), status, None)
            .await
            .0["data"]
            .clone()
    }
    pub(crate) async fn submit(self, path: &str, body: &Value, status: u16, key: &str) -> Value {
        self.check(Method::POST, path, Some(body.clone()), status, Some(key))
            .await
            .0["data"]
            .clone()
    }
}
