# Security

## Reporting a vulnerability

Please don't open a public issue. Use GitHub private vulnerability reporting:
go to the Security tab of this repository and click "Report a vulnerability",
or open https://github.com/rangertaha/fping-rs/security/advisories/new.

Include the version (`fping-rs --version`), how it was installed, and the steps
to reproduce. I'll reply as soon as I can and credit you in the release notes
unless you'd rather not be named.

## Supported versions

Only the latest release gets fixes.

## Scope

fping-rs opens raw and packet sockets and the packages give it CAP_NET_RAW.
Bugs that let it send packets the user didn't ask for, read memory it
shouldn't, or keep privileges it doesn't need are in scope.
