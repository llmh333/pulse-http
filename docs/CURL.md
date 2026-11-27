# cURL exchange

Use **cURL → Import cURL…** next to the request tabs. Paste a single cURL
command to create a new draft. Pulse parses literal arguments without running
the command. Review the draft before sending it.

Supported inputs include one HTTP(S) URL, the seven Pulse methods, duplicate
headers, Basic authentication, a Bearer Authorization header, inline JSON,
text, URL-encoded form data, and basic multipart and binary uploads. File
arguments in upload options create empty file selectors. Choose the files
in the Body editor before sending. Header files, input from stdin,
`--data @file`, and advanced multipart attributes are unsupported.

Use POSIX single or double quotes for literal arguments. Backslash-newline
continuations are supported. Shell substitutions, operators, redirects,
multiple URLs, URL globbing, and options for TLS overrides, proxies, or opening
configuration files are rejected. Use `-H 'Name;'` to set an empty header.
Removing an implicit header via `-H 'Name:'` is unsupported.

Use **cURL → Export cURL…** to copy a POSIX shell command for the current draft.
Recognized credentials, fields marked sensitive, protected URLs or bodies, and
local upload paths are masked by default. Choose **Include private values…**
and confirm **Show private values** to preview them. **Copy command** writes the
preview to the clipboard. Review a command for private data before sharing it.
A custom credential name or arbitrary text body can require marking it
sensitive or protecting it when saving the request.

Exports use enabled fields in their current order and leave environment
placeholders for manual substitution. Replace redacted values and upload
placeholders before use. The command uses cURL's own timeout and transport
defaults, skips local cURL configuration and proxies, and leaves redirects
disabled. Pulse and cURL can differ in transport headers and multipart
boundaries.
