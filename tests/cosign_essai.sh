#!/bin/sh
# Faux cosign : accepte seulement la version écrite dans .signe, et l'identité exacte du flux officiel.
[ "$4" = "https://github.com/Tom1419-git/zikasso/.github/workflows/images.yml@refs/tags/v$(cat /projet/.signe)" ] && [ "$6" = https://token.actions.githubusercontent.com ]
