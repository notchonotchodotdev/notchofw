# Security policy

## Reporting a vulnerability

Please don't open a public issue for a security problem. Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Include what you found, how to reproduce it, and the versions involved (`notcho doctor` prints them).

You'll get an answer as soon as it has been looked at. Once a fix ships, the advisory is published with credit to you unless you'd rather stay anonymous.

## Supported versions

Until 1.0, only the latest release gets security fixes. After 1.0, the latest minor release of each supported major version does.

## Scope

In scope: notcho.app and standalone apps built with `notcho build --app`, the Windows and Linux hosts, the plugin sandbox and its permissions, package signing and verification, the hosting handoff between apps, the developer connection, the CLI and the SDK.

Plugins written by other developers are their authors' responsibility; a way for a plugin to escape the sandbox or its permissions is in scope.
