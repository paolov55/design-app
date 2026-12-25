# Code signing: what it needs from you

Nothing has been bought or signed up for. Unsigned builds work, but each system
warns people before the first start. Prices and rules below were checked in
December 2026; check them again before paying.

## macOS: Apple Developer Program (US$99 a year)

Without it, everyone who downloads Kinwell Design has to allow it by hand in System
Settings. There is no free way around this.

1. Enrol at <https://developer.apple.com/programs/>. As an individual, your
   legal name is shown as the developer.
2. Create a **Developer ID Application** certificate and export it with its
   private key as a `.p12` file with a password. Without a Mac:
   ```sh
   openssl req -new -newkey rsa:2048 -nodes -keyout devid.key -out devid.csr -subj "/CN=Developer ID"
   # upload devid.csr under Certificates, download developerID_application.cer
   openssl x509 -inform der -in developerID_application.cer -out devid.pem
   openssl pkcs12 -export -legacy -inkey devid.key -in devid.pem -out devid.p12
   ```
3. Create an app-specific password at <https://account.apple.com>, used for
   notarization (Apple's automated malware check).
4. In the GitHub repository, under *Settings → Secrets and variables → Actions*,
   add:

| Secret | Value |
|---|---|
| `MACOS_CERT_P12_BASE64` | `base64 -w0 devid.p12` (on a Mac: `base64 -i devid.p12`) |
| `MACOS_CERT_PASSWORD` | the `.p12` password |
| `MACOS_SIGN_IDENTITY` | `Developer ID Application: Your Name (TEAMID)` |
| `APPLE_ID` | the account's email |
| `APPLE_TEAM_ID` | the 10-character team ID |
| `APPLE_APP_PASSWORD` | the app-specific password |

Keep the key and `.p12` out of the repository.

## Windows: pick one

| Option | Cost | Who can use it |
|---|---|---|
| Microsoft Store (needs an MSIX package, not built yet) | no certificate to buy | anywhere |
| Azure Artifact Signing | about US$10 a month | individuals in the USA or Canada; organizations in the USA, Canada, EU, UK and some others |
| OV certificate from a certificate authority | about US$150 to 300 a year | anywhere |
| No signature | free | anyone, with a SmartScreen warning |

A signature does not remove the SmartScreen warning at once: reputation builds
with downloads. EV certificates no longer skip that, so they are not worth the
extra price for this.

New certificates keep their key in hardware or a cloud service, so there is no
key file to upload. The service gives you a command line tool. Put the command
that signs one file in the secret `WINDOWS_SIGN_COMMAND`, with `{file}` where
the path goes, for example:

```
signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /sha1 <thumbprint> {file}
```

The release workflow then signs `kinwell-design.exe`, the uninstaller and the installer.
Installing the service's tool and signing in on the runner is one more workflow
step, which depends on the service you choose.

## Before the first public release

- **App identifier.** `app.kinwell.design` in `packaging/macos/Info.plist` is a
  placeholder. Use a domain you own, reversed, and do not change it afterwards.
- **Publisher name.** The Windows installer says `Kinwell Design`. A signed build shows
  the name on the certificate.
- **Product name.** Do a trademark search for "Kinwell Design"
  before you publish under that name.
