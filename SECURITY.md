# Reporting a vulnerability

Use [GitHub’s private reporting form](https://github.com/jeromegn/offscript/security/advisories/new)
to report a suspected vulnerability in Offscript, its installer, or its
playground. Please keep details and reproductions out of public issues,
discussions, and pull requests while we investigate.

Include what you can reproduce, the impact you observed, and the smallest
example that shows it. Tell us which operating system and CPU you used,
along with the output of `offscript --version` or the Git revision. For an
embedded application, include the host permissions and limits you configured.
For the playground, include the browser version.

Replace secrets and personal data with dummy values. If a credential was
exposed, revoke it with the provider before sending your report.

## What to report

Examples include a guest bypassing a host permission, data leaking between
tenants, a request escaping an isolation boundary, or an installer accepting
an archive that fails verification. If you're unsure whether a behavior is
intended, please report it privately.

The CLI is designed for trusted programs. It can load local files, and
`--node` gives scripts access to the filesystem and environment. See the
[security model](docs/security.md) for the permissions each mode grants and
the controls available to embedders.
