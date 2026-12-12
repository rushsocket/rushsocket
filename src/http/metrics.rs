use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use http_body::{Body as HttpBody, Frame, SizeHint};

use crate::metrics::Metrics;

/// Count data as it is consumed, including chunked bodies and error responses.
/// Preserve size hints and trailers without buffering the stream.
struct CountedBody<F> {
    inner: Body,
    count: F,
}

impl<F: Fn(u64) + Unpin> HttpBody for CountedBody<F> {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let frame = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &frame
            && let Some(data) = frame.data_ref()
        {
            (self.count)(data.len() as u64);
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

pub(super) async fn record_api_call(
    State(metrics): State<Arc<Metrics>>,
    request: Request,
    next: Next,
) -> Response {
    metrics.http_calls.fetch_add(1, Relaxed);
    let inbound = metrics.clone();
    let request = request.map(|inner| {
        Body::new(CountedBody {
            inner,
            count: move |n| {
                inbound.http_bytes_received.fetch_add(n, Relaxed);
            },
        })
    });
    next.run(request).await.map(|inner| {
        Body::new(CountedBody {
            inner,
            count: move |n| {
                metrics.http_bytes_sent.fetch_add(n, Relaxed);
            },
        })
    })
}
