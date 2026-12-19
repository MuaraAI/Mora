Test-only TLS material for `tests/net_tls_upgrade.rs`. Never used outside tests.

- `ca.pem`: throwaway CA (CN=Mora Test CA), valid 100 years.
- `server.pem` / `server.key`: leaf for DNS name `localhost`, signed by that CA.

Regenerate with openssl (prime256v1, `-days 36500`, SAN `DNS:localhost`) if ever needed.
