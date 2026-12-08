# nexa-network

One HTTP client, one policy. Everything Nexa downloads goes through here.

- **HTTPS only.** `http://` is rejected unless the host is loopback and
  `allow_plaintext_loopback` is set (tests and local registries).
- **Size caps.** A response larger than `max_body_bytes` is aborted mid-stream, so a hostile
  server cannot exhaust memory.
- **Bounded retries** with exponential backoff for transport errors and 5xx, never for 4xx.
- **Conditional requests** via `ETag` / `Last-Modified`, so metadata refresh is cheap.
- **No redirects to a different scheme/host** are followed silently: the redirect policy is
  restricted to the origin that was requested.
- Bodies are returned as bytes; verification happens in `nexa-security`, not here.

The `Fetcher` trait makes the whole repository layer testable offline.
