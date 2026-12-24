# Download request policy

The download configuration accepts an optional `network` section. Omitted fields
retain these defaults; profiles in the job service use the same configuration.

```yaml
network:
  asset_http_version: auto # auto or http1; applies to CDN catalog/resource requests
  connect_timeout_ms: 10000
  download_timeout_ms: 60000
  snapshot_timeout_ms: 10000
  refresh_timeout_ms: 30000
  revalidate_interval_ms: 120000
  snapshot_retry: {attempts: 3, delay_ms: 500, max_delay_ms: 5000}
  catalog_retry: {attempts: 3, delay_ms: 250, max_delay_ms: 5000}
  asset_retry: {attempts: 3, delay_ms: 250, max_delay_ms: 5000}
```

Request timeouts must be 100–300,000 milliseconds. `download_timeout_ms` covers
a complete catalog or asset request, including its body. Snapshot reads and
version refreshes override that request timeout with their respective values.
The connection timeout applies to every request. These are per-attempt bounds;
the job service's `timeout_seconds` separately bounds the complete operation.

Each retry policy allows 1–8 total attempts, including the first request.
Only transport errors, HTTP 429, HTTP 5xx and resources of a wrong length are retried; a
resource has a wrong length when its catalog names another one. Backoff doubles from
`delay_ms`, capped by `max_delay_ms`. The initial delay must be 1–10,000 ms;
the cap must be at least that delay and at most 30,000 ms. Setting attempts to
1 disables retries. Policies do not interpret Retry-After or add jitter.

`snapshot_retry` covers the refresh/read/validate sequence: a transient read
failure can repeat the version refresh. Unavailable or stale snapshots, changed
identity, authentication failures, redirects, format errors and integrity
failures remain terminal. Catalog and asset policies restart the unpublished
file from byte zero. Cancelling during backoff stops the pending retry and
removes the operation's staging directory; verified cache entries survive.

`revalidate_interval_ms` permits 1,000–120,000 ms. The interval is checked
between download batches, not by a background timer, so an active batch can
extend the elapsed interval. Final snapshot revalidation before asset publication
is mandatory regardless of this setting. Version refresh still requires the
separate `refresh_token_env`; snapshot reads always use the internal token.
Credentials remain scoped to their original API or CDN origins, with redirects
disabled.

## Download cache

`assets.cache_directory` keeps every downloaded file as the CDN sent it, so encrypted bundles stay
encrypted. The catalogs of the game name a hash, a CRC and a size for each file. The cache follows
these values: a new resource version requests only the files that changed, and an older version
finds its files again. Region, environment, platform, CDN root, path and provider belong to the
identity of an entry as well, so none of them ever shares a file with another.

- **Other catalogs.** The values count only when the size is not zero and the file name ends with the
  same hash, as Addressables names bundles, and when all rows of the file agree. Any other file keeps
  the rule of updater 1.2.9: its entry belongs to one catalog of one version.
- **CRI files** have no CRC in the catalogs. Their entries rely on the hash and the size.
- **Changed keys.** The identity does not contain the bundle key. When a cached file cannot be
  decrypted, or is not what the catalog describes, the updater logs `cache_entry_refused`, downloads
  the file once more and replaces the entry.
- **Work that remains.** The cache saves requests. Every run still copies, hashes and verifies all
  files of its selection.
- **Space.** Entries stay until a [limit](#cache-limits) removes them, and there is none by default. The
  entries of updater 1.2.9 and earlier are not used for files with a known content: the first run after
  the update downloads them again, about 8 GB for a full catalog. To free the space of the old entries,
  set a limit or delete the cache directory before that run, unless something else is stored in it.

One updater at a time can use a cache directory; another one ends with `cache_busy`.

### Cache limits

```yaml
assets:
  cache_directory: ./downloads/cache
  cache_max_bytes: 21474836480 # 20 GiB
  cache_max_entries: 100000
```

Both limits are optional and independent of each other. They must be positive, `cache_max_entries` is
at most 1,000,000, and they need a `cache_directory`. Without them nothing is ever removed.

- **When.** A run that has published its download removes the least recently used entries until the
  limits hold. A run that fails or is cancelled removes nothing. While a run works, the directory also
  holds what it downloads, so leave free space for that beyond the limit.
- **What stays.** The files of the run itself are never removed, not even when they alone exceed a
  limit. The updater then logs `cache_over_limit`, and nothing else is left in the cache.
- **How much.** Allow for at least one full catalog, about 8 GB, and for the changed files of the versions
  you want to keep. The limits are those of the directory: when profiles or languages share it, give all
  of them the same limits, with room for all their files together. A limit below one full catalog does not
  hold after a full download, and it empties the cache for everybody else: another selection, language or
  older version then always misses.
- **Last use.** The modification time of `metadata.json` in an entry records it. A hit renews this time
  only while a limit is set, so the first run with a limit orders the other entries by their download.
  Entries with the same time go in the order of their names.
- **Size.** The limit counts the length of the files in the entries, not the space they take on the disk.
  Only names of 64 hexadecimal digits count as entries, and only they are removed. The entries of the
  [decoded cache](EXPORT_CACHE.md) have such names too, so give that cache another directory.
- **Problems.** When an old entry cannot be removed, the updater logs `cache_trim_failed`. The download is
  complete nevertheless, and the next run tries again. A run that is cancelled at this point has
  published its download already, so the directory stays although the run ends as cancelled.

## Explicit API and CDN forward proxies

API version refresh/snapshot requests and CDN catalog/asset requests use separate clients:

```yaml
network:
  api_proxy:
    url_env: SIRIUS_API_PROXY_URL
    authorization_env: SIRIUS_API_PROXY_AUTHORIZATION # optional full header value
  cdn_proxy:
    url_env: SIRIUS_CDN_PROXY_URL
    authorization_env: SIRIUS_CDN_PROXY_AUTHORIZATION
```

Each URL must be an HTTP or HTTPS proxy origin, without userinfo, path, query or fragment
(for example `http://127.0.0.1:8080`). Authorization is the complete Proxy-Authorization value,
for example `Basic BASE64_VALUE` or a proxy-supported bearer scheme, stored in the referenced
environment variable. Proxy URLs and authentication values are never serialized in receipts
or offline check results. Missing environment variables and malformed values fail before requests.

Omitting a proxy uses direct connections. Ambient `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`,
`NO_PROXY` and OS proxy discovery are disabled. To migrate an environment-based deployment,
explicitly reference the desired URL variable in the appropriate configuration. A configured
proxy applies to every request in that client, including loopback destinations, with no bypass
or fallback to direct connections. Different region profiles may use different proxies.

HTTPS origins use CONNECT, followed by normal origin certificate validation inside the tunnel;
HTTPS proxy certificates are also validated. Proxy authentication belongs to the proxy transport,
never an origin default header. HTTP origins use standard forward-proxy requests, whose headers
(including origin authentication) are visible to that proxy. The existing API/CDN credential
scope checks and no-redirect policy still apply. SOCKS/PAC/custom trust roots are not configured
by these fields. Storage publication has its own transport and is unaffected.

Existing connection and request deadlines bound proxy connections and requests. An HTTP 407
response is terminal. A failed HTTPS CONNECT may be reported as a transport error by reqwest
and retried within the configured attempt bound; it never bypasses the proxy. Redirects remain
terminal and are never followed with either proxy or origin credentials.

## CDN HTTP version

`network.asset_http_version` restores Haruki's `server.asset_http_version` choice for Sirius
catalog and asset downloads. The default `auto` negotiates HTTP/2 through TLS ALPN when offered
and otherwise uses HTTP/1.1. `http1` forces HTTP/1.1, including inside a configured CONNECT
tunnel. This setting does not force HTTP/2, enable cleartext prior knowledge, disable TLS
verification or change credentials, retry policy or receipt identity. Snapshot/version control
clients keep their independent default negotiation. HTTP/2 is enabled in production dependencies,
not just the development fixture dependency. Unknown values are rejected during config loading.
