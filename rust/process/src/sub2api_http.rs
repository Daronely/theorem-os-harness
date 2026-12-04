use napi::{
    Env, Error, JsObject, Result,
    bindgen_prelude::{Buffer, ToNapiValue},
};
use napi_derive::napi;
use std::{
    future::Future,
    sync::{Arc, LazyLock},
};
use theoremos_solver::sub2api_http::Exchange;
use tokio::runtime::{Builder, Runtime};

// Create the HTTP event loop only in a host that actually admits a gateway request.
static RUNTIME: LazyLock<std::io::Result<Runtime>> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
});

pub(super) fn promise<T: ToNapiValue + Send + 'static>(
    env: Env,
    future: impl Future<Output = std::result::Result<T, &'static str>> + Send + 'static,
) -> Result<JsObject> {
    let runtime = RUNTIME
        .as_ref()
        .map_err(|_| Error::from_reason("upstream_runtime_failed"))?;
    let (deferred, promise) = env.create_deferred()?;
    runtime.spawn(async move {
        match future.await {
            Ok(value) => deferred.resolve(move |_| Ok(value)),
            Err(reason) => deferred.reject(Error::from_reason(reason)),
        }
    });
    Ok(promise)
}

#[napi(object)]
pub struct ResponseHead {
    pub status: u16,
    pub content_type: String,
}

#[napi]
pub struct Sub2apiExchange(Arc<Exchange>);

#[napi]
impl Sub2apiExchange {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self(Arc::default())
    }

    #[napi]
    pub fn start(
        &self,
        env: Env,
        port: u16,
        key: String,
        streaming: bool,
        body: String,
    ) -> Result<JsObject> {
        let exchange = self.0.clone();
        promise(env, async move {
            let (status, content_type) = exchange.start(port, key, streaming, body).await?;
            Ok(ResponseHead {
                status,
                content_type,
            })
        })
    }

    #[napi]
    pub fn read(&self, env: Env) -> Result<JsObject> {
        let exchange = self.0.clone();
        promise(
            env,
            async move { Ok(exchange.read().await?.map(Buffer::from)) },
        )
    }

    #[napi]
    pub fn cancel(&self) {
        self.0.cancel();
    }
}
