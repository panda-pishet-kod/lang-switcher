# Download warnings and the installer's certificate

English · [Русский](certificate.ru.md) · [All documents](README.md)

## Download and install

Releases are on the [Releases](https://github.com/panda-pishet-kod/lang-switcher/releases) page of this repository and on the
[download page](https://panda-pishet-kod.dev/en/langswitcher/download/) of the site. The installer
speaks the language of your Windows.

**If the browser or Windows warns you.** The program is signed with the author's own certificate,
not one from a certification authority, and a new release is still downloaded rarely, so you will
see warnings — this is expected:

- **Edge:** in Downloads, "…" → "Keep", then in the dialog "Delete ▾" → "Keep anyway".
- **Chrome:** "Download suspicious file".
- **Windows** may show "Windows protected your PC" — "More info" → "Run anyway". Then the yellow UAC
  prompt — "Yes".

Every window, step by step: [Edge](https://panda-pishet-kod.dev/en/langswitcher/download/edge/) · [Chrome](https://panda-pishet-kod.dev/en/langswitcher/download/chrome/) · [Opera](https://panda-pishet-kod.dev/en/langswitcher/download/opera/) · [Yandex Browser](https://panda-pishet-kod.dev/en/langswitcher/download/yandex/) · [Firefox](https://panda-pishet-kod.dev/en/langswitcher/download/firefox/).
You can check the file against the SHA-256 on its release page.

**What the installer does with a certificate.** Your Windows does not trust the author's
certificate, so the installer creates one of its own on your computer, "Lang Switcher (local)": good
**for code signing only**, not a certification authority, for 30 years. It signs the program with it,
**destroys the private key at once**, and puts the public part into the computer's Trusted Root
Certification Authorities. Uninstalling the program removes that certificate. If you would rather
not have it, run `LangSwitcher-setup.exe /NOLOCALCERT`: you get a copy of the program without the
certificate, which works everywhere except in programs run as administrator.

## Requirements

Windows 10 or Windows 11, 64-bit. No runtime to install, no account, no internet needed to work.

## Why the program asks Windows for `uiAccess`, the two versions, the signature

*This part stood in «Security and trust»; the rest of that section — what the program keeps and what goes over the network — is in [PRIVACY.md](../PRIVACY.md).*

**Why the program asks Windows for `uiAccess`.** Windows does not let an ordinary program see the
keys typed into the window of a program run as administrator, or type into it. The `uiAccess` flag
of the program's manifest lifts that wall for the keyboard hook and for the keys the program types,
and only for them: it gives no administrator rights. Windows grants it only to a program in a
protected folder such as `Program Files`, signed with a certificate the computer trusts. The secure
desktop — the UAC prompt, `Ctrl+Alt+Del`, the sign-in screen — stays out of reach all the same.

**The full and the base version.** The installer puts the full version, with `uiAccess`, when the
program can be trusted on your computer: by the author's signature, or by the certificate it makes
there (see [What the installer does with a certificate](#download-and-install)). Otherwise, or with
`LangSwitcher-setup.exe /NOLOCALCERT`, it puts the base version: the same code without `uiAccess`,
which works everywhere except in the windows of programs run as administrator.

**The signature, honestly.** The program and the installer are signed with the author's own
certificate, "Panda Koder", not one from a certificate authority, so the UAC prompt of the installer
is yellow and names an unknown publisher. Updates are installed by the same installer, by itself,
without a UAC prompt. The source of every release is in this repository under its tag (`e116` is
1.6.0).
