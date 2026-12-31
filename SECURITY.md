# Security

Wavewalk reads data that any device nearby can send, and capture files from other people, so reports about security problems are very welcome.

## Report a problem

**Please do not open a public issue.** Report it privately on GitHub: [Report a vulnerability](https://github.com/alexblaeuer/wavewalk/security/advisories/new). Only you and the maintainer can see the report.

Helpful details are:

- the version of Wavewalk (**Main menu > About Wavewalk**) and your distribution
- what an attacker could do, and what they need for it
- the steps to reproduce it, with a capture file if one is needed

Never include real network names, addresses or captures of networks around you. Use made-up ones instead.

Wavewalk is maintained by one person in their spare time, so there is no guaranteed response time. Once a fix is released, the problem is published as a security advisory, which names you if you like.

## Supported versions

Only the [latest release](https://github.com/alexblaeuer/wavewalk/releases/latest) gets security fixes.

## What counts

For example:

- a network or a capture file that crashes or freezes Wavewalk, or runs commands on your computer
- a network name that is shown as formatted text, or that hides or imitates other parts of the window
- a network name that becomes a formula when an exported CSV file is opened in a spreadsheet
- a network connection that Wavewalk makes by itself
- a way to get administrator rights through Wavewalk

These are known limits, not vulnerabilities:

- Anyone can send a network with any name, address and properties. Wavewalk shows what it receives and cannot tell whether an access point is genuine.
- Hints about weak security rely on what a network says about itself. They do not prove that a network is safe.
- Exports and capture files contain names and addresses of networks around you, unencrypted.

For a problem in a library that Wavewalk uses, please report it to that project. Tell us too if Wavewalk is affected.

No independent expert has reviewed the security of Wavewalk so far. The [README](README.md#permissions) and [SPEC.md](SPEC.md) describe which permissions it needs and how it treats data from outside.
