use std::time::{Duration, Instant};

use crate::models::{ConnectionTestResult, LineProbe, TestAttempt};
use crate::services::http::{self, gateway_error};

fn count_models(body: &str) -> usize {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("data").and_then(|d| d.as_array()).map(|a| a.len()))
        .unwrap_or(0)
}

/// 对 /v1/models 连续测 3 次（不产生计费请求）；主线路连接失败时自动切 aiapi 备用线路
pub async fn run(key: &str) -> ConnectionTestResult {
    let mut attempts = Vec::new();
    let mut model_count = 0usize;
    let mut last_error: Option<String> = None;

    for _ in 0..3 {
        let started = Instant::now();
        let result = http::send_api_timed(|base| {
            http::signed_request(
                reqwest::Method::GET,
                &format!("{base}/v1/models"),
                Some(key),
                None,
            )
        })
        .await;
        match result {
            Ok(r) => {
                if r.status == 200 {
                    let count = count_models(&r.body);
                    if count > 0 {
                        model_count = count;
                    }
                    attempts.push(TestAttempt {
                        ok: true,
                        status: Some(r.status),
                        ttfb_ms: r.ttfb_ms,
                        total_ms: r.total_ms,
                        error: None,
                    });
                } else {
                    let err = gateway_error(r.status, &r.body);
                    last_error = Some(err.message.clone());
                    attempts.push(TestAttempt {
                        ok: false,
                        status: Some(r.status),
                        ttfb_ms: r.ttfb_ms,
                        total_ms: r.total_ms,
                        error: Some(err.message),
                    });
                }
            }
            Err(e) => {
                let elapsed = started.elapsed().as_millis() as u64;
                last_error = Some(e.message.clone());
                attempts.push(TestAttempt {
                    ok: false,
                    status: None,
                    ttfb_ms: elapsed,
                    total_ms: elapsed,
                    error: Some(e.message),
                });
            }
        }
    }

    let ok_count = attempts.iter().filter(|a| a.ok).count();
    let ok = ok_count > 0;
    let message = if ok_count == attempts.len() {
        format!("连接正常，已获取 {model_count} 个可用模型。")
    } else if ok_count > 0 {
        format!(
            "接口可连通（{ok_count}/{} 次成功），已获取 {model_count} 个可用模型；偶发失败请查看下方详情。",
            attempts.len()
        )
    } else {
        last_error.unwrap_or_else(|| "连接失败，请检查网络后重试。".to_string())
    };

    ConnectionTestResult {
        ok,
        model_count,
        attempts,
        message,
    }
}


/// 探测一条官方线路的 /v1/models：只有 HTTP 200 才认为该线路可用，并返回真实延迟。
pub async fn probe_line(base_url: &str, key: &str) -> LineProbe {
    let url = format!("{}/v1/models", base_url.trim_end_matches('/'));
    let started = Instant::now();
    let req = http::signed_request(reqwest::Method::GET, &url, Some(key), None)
        .timeout(Duration::from_secs(5));
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let latency = started.elapsed().as_millis() as u64;
            let _ = resp.text().await;
            let ok = status == 200;
            let error = if ok { None } else { Some(format!("HTTP {status}")) };
            LineProbe {
                url: base_url.to_string(),
                ok,
                status: Some(status),
                latency_ms: Some(latency),
                error,
            }
        }
        Err(e) => {
            let err = http::map_reqwest_error(&e);
            LineProbe {
                url: base_url.to_string(),
                ok: false,
                status: None,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                error: Some(err.message),
            }
        }
    }
}

/// 同时探测官方主线路与备用线路：各自独立测量，不互相阻塞到超时串行累加。
pub async fn probe_official_lines(primary_base: &str, fallback_base: &str, key: &str) -> (LineProbe, LineProbe) {
    let (a, b) = tokio::join!(
        probe_line(primary_base, key),
        probe_line(fallback_base, key),
    );
    (a, b)
}
