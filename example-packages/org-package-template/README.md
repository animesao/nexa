# Example App — template for nexa-linux organization

This is a template package for submission to the https://github.com/nexa-linux organization.

## How to use this template

1. Copy this directory to `packages/<your-vendor>/<your-package>/` in your fork of `nexa-linux/packages`
2. Replace `vendor.example-app` with `<your-vendor>.<your-package>` everywhere
3. Update `package.toml` with your package details
4. Update `flake.nix` with your build instructions
5. Replace `src/main.c` with your source code
6. Send a Pull Request to `nexa-linux/packages`

## How users install your package

Once accepted:

```bash
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <fingerprint>
nexa sync nexa-linux
nexa install vendor.example-app
```

## License

MIT