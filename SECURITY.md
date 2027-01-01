# Security

## Report a problem

Please do not open a public issue. Use **Report a vulnerability** on the Security tab of this repository. Say which version you used and how to repeat it.
Fixes go into the latest version only.

## Before real use

Echoes is a prototype. It has not had an independent security audit or penetration test.

- Use a paid Google key, and decide which material may be sent to Google at all.
- Sound, scans and pictures are sent to the model without masking, and masking of text can miss names.
- Keep it on a private network where you can. A tunnel or load balancer that ends TLS can see what passes through.
- Keep the master key, the backups and the audit heads apart.
- Never put `.env` or `secrets/` into a repository.
