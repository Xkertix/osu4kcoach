# Security & Privacy

## How OAuth login works
- The desktop app requests only minimal read-only scopes: `public identify`.
- During login, the app opens a temporary local listener on `127.0.0.1` (random ephemeral port, 180s timeout) and validates a per-login random `state` nonce to prevent CSRF.
- The OAuth client secret is **never** embedded in the app binary. Code exchange and token refresh are relayed through `https://taktix-auth.xkertix.workers.dev`.
- Prefer not to use the hosted relay? You can enter your own osu! OAuth `client_id` and `client_secret` in Settings (`client_credentials`, `public` scope, sent directly to `https://osu.ppy.sh/oauth/token`).

## Auto-updater verification
- Updates are downloaded strictly from `https://github.com/Xkertix/taktix-4k-mania/releases/download/`.
- Redirects are restricted to HTTPS on GitHub domains (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`).
- Before launching any update executable, the app enforces size limits and verifies its SHA-256 hash against the GitHub release asset `digest` and/or `SHA256SUMS.txt`.
- Imported map catalogs (`catalog_4k.json.gz`) enforce strict compressed and decompressed size limits.

## Reproducible releases & antivirus warnings
- Windows release binaries are built automatically from source via GitHub Actions (`.github/workflows/release.yml`) together with `SHA256SUMS.txt`.
- Because the executable is currently not code-signed, Windows SmartScreen or some antivirus engines may show an "Unknown publisher" warning. You can verify the SHA-256 checksum on the GitHub Release page or build from source.