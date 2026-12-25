//! Liveness helpers for `iris doctor`: a plain `PING` and the Valkey/Redis
//! Cluster state. Both run over the shared [`IrisConn`] (single-node or cluster).

use iris_core::DomainError;

use crate::conn::IrisConn;

/// `PING` the server. `Ok(())` means reachable.
///
/// # Errors
/// Returns a dependency error if the server is unreachable or does not reply `PONG`.
pub async fn ping(conn: &IrisConn) -> Result<(), DomainError> {
    let mut c = conn.clone();
    let pong: String = redis::cmd("PING")
        .query_async(&mut c)
        .await
        .map_err(|e| DomainError::dependency(format!("redis ping: {e}")))?;
    if pong.eq_ignore_ascii_case("pong") {
        Ok(())
    } else {
        Err(DomainError::dependency(format!(
            "unexpected PING reply: {pong}"
        )))
    }
}

/// The cluster's `cluster_state` from `CLUSTER INFO` (e.g. `"ok"` or `"fail"`).
///
/// # Errors
/// Returns a dependency error if the command fails (e.g. the server is not in
/// cluster mode, or is unreachable).
pub async fn cluster_state(conn: &IrisConn) -> Result<String, DomainError> {
    let mut c = conn.clone();
    let info: String = redis::cmd("CLUSTER")
        .arg("INFO")
        .query_async(&mut c)
        .await
        .map_err(|e| DomainError::dependency(format!("cluster info: {e}")))?;
    Ok(info
        .lines()
        .find_map(|l| l.trim().strip_prefix("cluster_state:"))
        .unwrap_or("unknown")
        .trim()
        .to_string())
}

/// The number of entries in a stream (`XLEN`), or `0` if the key does not exist.
///
/// # Errors
/// Returns a dependency error if the command fails (e.g. the server is unreachable).
pub async fn stream_len(conn: &IrisConn, stream: &str) -> Result<u64, DomainError> {
    let mut c = conn.clone();
    let len: i64 = redis::cmd("XLEN")
        .arg(stream)
        .query_async(&mut c)
        .await
        .map_err(|e| DomainError::dependency(format!("xlen {stream}: {e}")))?;
    Ok(u64::try_from(len).unwrap_or(0))
}
