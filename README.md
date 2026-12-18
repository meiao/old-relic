# old-relic

A tiny stand-in for the New Relic collector. Point the **New Relic Java agent** at it and it forwards

* **metrics** (`metric_data`) → **VictoriaMetrics** (`/api/v1/import/prometheus`)
* **logs** (`log_event_data`) → **VictoriaLogs** (`/insert/jsonline`)

Everything else the agent sends (transaction traces, errors, events, spans, …) is acknowledged and dropped.
On `connect`, old-relic tells the agent not to collect those, so they are mostly never sent.

## Run

```sh
cargo run --release -- --vm-url http://localhost:8428 --vl-url http://localhost:9428
# or: docker compose up / podman-compose up   (starts old-relic + VictoriaMetrics + VictoriaLogs)
```

Options (all also available as `RELIC_*` env vars, see `--help`): `--listen`, `--vm-url`, `--vl-url`,
`--sink-token`, `--license-keys`, `--public-host`, `--tls-cert/--tls-key`, `--tls-self-signed`.

## Point the Java agent at it

Recent agents always use HTTPS, so run old-relic with TLS and make the JVM trust the certificate:

```sh
old-relic --tls-self-signed relic.example.com,localhost     # writes relic-cert.pem / relic-key.pem
keytool -importcert -alias old-relic -file relic-cert.pem -cacerts -storepass changeit -noprompt
```

`newrelic.yml` (or `-Dnewrelic.config.*` / `NEW_RELIC_*` env vars):

```yaml
common:
  license_key: anything-40-chars-long   # or restrict with --license-keys
  app_name: My App
  host: relic.example.com
  port: 8443
  application_logging:
    forwarding:
      enabled: true
```

`preconnect` redirects the agent to the request's `Host` (without port); use `--public-host` to override.

## Data model

### Metrics

The agent sends per-minute aggregates. Each metric yields six samples, timestamped at the harvest end:

| series | meaning |
|---|---|
| `newrelic_metric_count` | call count |
| `newrelic_metric_total` | total time (seconds) |
| `newrelic_metric_total_exclusive` | exclusive time |
| `newrelic_metric_min` / `_max` | min / max |
| `newrelic_metric_sum_of_squares` | sum of squares |

Labels: `name` (e.g. `WebTransaction/Spring/...`), `scope` (when set), `app` (`app_name` joined by `;`), `host`.

```promql
sum(newrelic_metric_total{name="HttpDispatcher",app="My App"}) / sum(newrelic_metric_count{name="HttpDispatcher",app="My App"})
```

Apdex metrics reuse the slots (count=satisfying, total=tolerating, total_exclusive=frustrating).

### Logs

One VictoriaLogs entry per log event: `_msg`, `_time`, `level`, `app`, `host` plus all other attributes
(nested keys flattened with dots, e.g. `entity.guid`). Stream fields: `app,host`.

## Behaviour notes

* Gzip and deflate request bodies are supported.
* Unknown `run_id` (e.g. after a restart) → HTTP 410, so the agent reconnects automatically.
* Sink failure → HTTP 503 so the agent retries rather than silently losing data.
* Run state is in memory only.

## Develop

`cargo test` runs an end-to-end test against mock Victoria endpoints. The protocol was implemented from
knowledge of the agent's collector protocol (v17) and has not been verified against a live agent — if an
agent version misbehaves, run with `RUST_LOG=debug` and open an issue with the method/payload.
