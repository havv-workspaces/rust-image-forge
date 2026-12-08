# Security policy

## Supported versions

Only the latest release (the newest `vX.Y.Z` tag, built from `main`) receives security fixes. There are no backports to older versions.

## Reporting a vulnerability

Please report privately through GitHub private vulnerability reporting: open the "Security" tab of this repository and choose "Report a vulnerability". Do not open a public issue or pull request for a vulnerability. (The repository owner must have private vulnerability reporting enabled in the repository settings for this to work.)

Fallback: if the "Report a vulnerability" button is not available, open a GitHub issue titled "Security contact request" WITHOUT any details of the vulnerability, and the maintainer will answer with a private channel.

Include the affected version or commit, a description of the impact and, if possible, a minimal input file or request that reproduces it. Please do not send real personal images.

You can expect an acknowledgement within 7 days and a first assessment within 14 days. This is a one-person, best-effort project: fix times depend on severity and complexity, and I will keep you updated in the private report. Credit in the release notes is given on request.

## Scope

In scope:

- The Rust conversion core and the wasm package: memory safety, panics, hangs or unbounded memory on crafted input (decompression bombs, hostile SVG or CSS), bypasses of the documented limits, any way for image data to leave the device.
- The counter Worker (`POST /api/events`): anything that stores or exposes IP addresses, User-Agent, Referer, Origin, file data or other personal data, input validation, abuse of the D1 quota beyond the documented behaviour.
- The release workflows and artifacts: anything that lets an untrusted party change what is published.

Scope note: the converter runs entirely on the client, and the only server-side component is the counter endpoint, which stores daily counts per format pair and nothing else. Vulnerabilities are therefore expected in the client-side code, the counter endpoint and the release pipeline listed above.

Out of scope:

- Cloudflare's own edge, firewall and analytics logs, and the security of Cloudflare or of the visitor's browser.
- Slow or heavy but correctly refused or interrupted conversions (the app is expected to show an error rather than hang).
- Reports that require a modified browser, a malicious extension or physical access to the device.
