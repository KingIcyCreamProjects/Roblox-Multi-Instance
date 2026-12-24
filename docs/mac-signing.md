# Mac signing

macOS remembers who may use Accessibility and Screen Recording by the app's signature. RMI used to be signed ad hoc, and that signature is different in every build, so every update lost both. Signed with the same certificate every time, the rule macOS stores is `identifier "com.kingicycreamprojects.robloxmultiinstance" and certificate leaf = H"..."`, and that stays true for the next version.

The certificate is self-made and free. It isn't an Apple one, so Gatekeeper still warns on the first install, like before.

## Make the certificate (once)

In Git Bash or a Mac terminal, in an empty folder outside the repo:

```bash
export MSYS_NO_PATHCONV=1   # Git Bash would turn /CN= into a path
openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 7300 -subj "/CN=RMI Self-Signed" \
  -addext "basicConstraints=critical,CA:false" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=critical,codeSigning" \
  -keyout rmi.key -out rmi.crt
openssl rand -hex 24 > rmi.pass
openssl pkcs12 -export -inkey rmi.key -in rmi.crt -name "RMI Self-Signed" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 \
  -out rmi.p12 -passout file:rmi.pass
```

The name has to be `RMI Self-Signed`: `release.yml` looks for it. The old ciphers are on purpose, macOS can't import what OpenSSL 3 writes by default.

## Give it to the release workflow

```bash
R=KingIcyCreamProjects/Roblox-Multi-Instance
openssl base64 -A -in rmi.p12 | gh secret set MACOS_CERTIFICATE -R $R
gh secret set MACOS_CERTIFICATE_PASSWORD -R $R < rmi.pass
```

Store `rmi.p12` and `rmi.pass` somewhere safe, then delete the folder. GitHub never shows a secret again, and a new certificate means every Mac has to allow RMI once more.

## Try it

Actions, Release, Run workflow. That builds everything and publishes nothing. The step "The Mac app says who it is by its certificate" prints the rule and fails if it names the build instead of the certificate. Without the two secrets the build still works, is signed ad hoc and says so in a warning.

## The first update with it

macOS sees a new app one last time. In System Settings, Privacy & Security, remove RMI from Accessibility and from Screen Recording with the minus button, open RMI and allow both again. The old entries look switched on but no longer match. After that they stay.

## The vault key

macOS ties a Keychain entry to the exact build of any app without an Apple certificate, so up to 1.4.0 the first start after every update showed a password window. Since 1.4.1 a small program that never changes holds the key: `src-tauri/mac/rmi-key`, built from `rmi-key.c` next to it. RMI carries it, unpacks it into its data folder and asks it. It answers only a program that is signed with the certificate above, and it never opens a window. Moving the key over takes the password one last time: type it and click Always Allow.

Don't build it again without need: another build is another program for macOS, and everybody gets the window once more. The same goes for a new certificate, whose `H"..."` is written in `rmi-key.c`. If you have to, on a Mac:

```bash
clang -Os -Wall -Wextra -arch arm64 -arch x86_64 -mmacosx-version-min=11.0 \
  -framework Security -framework CoreFoundation rmi-key.c -o rmi-key
strip rmi-key
codesign -f -s - -i com.kingicycreamprojects.rmi-key -o runtime rmi-key
```
