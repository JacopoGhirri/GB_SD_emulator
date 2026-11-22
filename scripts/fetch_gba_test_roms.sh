#!/usr/bin/env bash
# Download the freely distributable GBA test ROMs (and the .asm sources, for reading).
#
# Sources, each pinned to a commit and verified per file with SHA-256 (trust on first use:
# the hashes were computed from the first download on 2026-11-22; GitHub publishes none):
#   - https://github.com/jsmolka/gba-tests  (MIT)
#   - https://github.com/DenSinH/FuzzARM    (GPL-3.0: downloaded for LOCAL USE ONLY, never
#     commit or redistribute it; CLAUDE.md section 10)
# Output: tests/roms/gba/jsmolka/<suite>/...  and  tests/roms/gba/fuzzarm/*.gba
# (tests/roms/ and *.gba are gitignored).
#
# Idempotent. Offline: prints a note and exits 0, so the ROM tests skip instead of failing.
# Checksum mismatch: deletes the download and exits 1.

set -u

JSMOLKA_COMMIT="a7113b67e63f83a9b321696ddd7042ccfad6c881"
FUZZARM_COMMIT="a675329cd57da48e3e406216ba2d79dd7e09ee20"
# GBA_FETCH_BASE_* let the failure-path checks point at a wrong or unreachable host.
JSMOLKA_BASE="${GBA_FETCH_BASE_JSMOLKA:-https://raw.githubusercontent.com/jsmolka/gba-tests/${JSMOLKA_COMMIT}}"
FUZZARM_BASE="${GBA_FETCH_BASE_FUZZARM:-https://raw.githubusercontent.com/DenSinH/FuzzARM/${FUZZARM_COMMIT}}"

# path:sha256
JSMOLKA_FILES=(
  "arm/arm.gba:77ee88662552bdc885c1080c0172ff119d54db791bd73b21808cf1ff1fe5b40e"
  "thumb/thumb.gba:b5cb2291df4ab314b31c598acd9bff2ccfa0b38efff29daadfe97422ce369b67"
  "memory/memory.gba:21024fb6aae6343f5f0466dd54e3149de1fbeb23f78e7d85a015c983684d2f87"
  "bios/bios.gba:9d7b369fa1aa661ff03692b3d79c6f644b623d72983d0fc890e6d87a0409a3c9"
  "save/none.gba:edb34ba6590d070c8a50cf0f3566b1e3cc679377b978224ff1b872d27f2b1630"
  "save/sram.gba:a37ad99c31e3f805eb05a00e498b65bd78e6f43a0a139cd695bea1f88229af2c"
  "save/flash64.gba:7e2aa32e943aedde88bd750eadcdbf55152d3a1ec61385011b7f15cd85b07c02"
  "save/flash128.gba:9ac50e51d3ce4209dbdf85e472e70c067d5827e9af1bb3e707f6bd9059d5f0c6"
  "ppu/hello.gba:38aed48b67bc0f701e8aa222b0c3334bd306bd29888707bb7224d81f5576c264"
  "ppu/stripes.gba:80d6cc05b5f289b9a2392621fc245270f08e9f0d77fd33982120cef240f5a504"
  "ppu/shades.gba:127ce348f17e4d5fd8a0821a7af757eda6109c66c9f7b8f7d1e0fa31831b407d"
  "nes/nes.gba:d990df112763087d0415b3785c1b4d31c0237794a704d0446fc5f5e474a44f98"
  "arm/arm.asm:eb708021f0bc77e022516e5770862c267a54513b45a4b0c81eae921b4a582283"
  "thumb/thumb.asm:090a6bb08b3813e2da9adef9705368d5c292bd563aeada82189f93b5b16e0f6e"
  "memory/memory.asm:03c62d6ac9d72e65698f1f444780657998510c1c63ec8fe62905b20419a9559c"
  "memory/mirrors.asm:e5f0a092d1d20042169adecb0ed69fcdb07d82546812dca41aed5a1a9ac6d3ff"
  "memory/video_strb.asm:a57e5cdd37b85029ff14e7f6aab75056fe488b94d325d8a323b9400785863420"
  "bios/bios.asm:aebc912f7634aca29d926bef61858d59c370a4d96728e53b4cc63d60641dd118"
  "save/none.asm:c4e580821325426b9d6c46197b339c3146d7aced7ea29656a6e024c0c44555bb"
  "save/sram.asm:7f2cc61e9cd0e58c4e1672deb7b93d827b64d7aecc9d292a0ee18d249ee8fcd8"
  "save/flash64.asm:6922c3d3189a78fd81ff095b89a51b6a168520bc5cbc145fff23846dde28ca95"
  "save/flash128.asm:3020e9bc9c36ba034dbd016fe1f292437e8dd4563ef1b7b3a206e0a6ebf1b8f9"
  "save/flash.asm:6a77b6d6f79b29d3898620e350c0ac924b5ddee6e1f8981e012af2b9dfdd9bf1"
  "save/flash.inc:58ece32e818d7acbb139e770cdd7f5bdad1a0ce742f7574611a7fcae1cd9561d"
  "ppu/hello.asm:d590bd610bba3bd9cfa6cb4f0169ae45fe2a7854c507315e0f8d683390791c18"
  "ppu/stripes.asm:acd64adfef5fa93f13a66489cd7a2016090a1d0c6739a951fd9908e9be04e39e"
  "ppu/shades.asm:334f67636c5d38af0f7bcd5ac1fc76b0a24c58e9b8c4a8d5f7bfb38f7ed59a51"
  "lib/constants.inc:b4dd3f4760ac1ae7e99cdc7e255f8220eed666e1ab821b150561db58e5d3b7ea"
  "lib/macros.inc:25b0ff553c4ca99d76ec82c8c9db874e25d6eed58e2e69fa27f1a0fe7a8c46d4"
  "lib/header.asm:e9d1e8c7b6382eeb1b7059423ec365e32911f702eadfa51804a2119438a87357"
  "lib/text.asm:77e579d6cf0db182fd24e8d420c8c0a81592d78197e8fb06accc8bcfb43db17e"
)
FUZZARM_FILES=(
  "ARM_DataProcessing.gba:c9b96170c8a511eb3bb8adcf42fbf39eb51be09bbe0470150a51224238ea2f64"
  "ARM_Any.gba:5db4e020a61a0760043cb66b7149fa1777501080dbfc1b956c9600d44a4500f5"
  "THUMB_DataProcessing.gba:ad48a27d7a956f703a8813358f61de866b0e9a9988fb5603c7b2af91d38b0adc"
  "THUMB_Any.gba:c89d9e0894d9ef5af5de6bf7819b32383acad535ec5ab8c7e5b4f6278dff34f6"
  "FuzzARM.gba:266e3d4f1dc231aadf9d296b13897cdc0de4c3cef73cf0c83806c0cef3422269"
)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)/tests/roms/gba"

# fetch_set <base-url> <dest-dir> <entries...>; returns 0 ok, 10 offline, 1 mismatch.
fetch_set() {
    local base="$1" dest="$2"; shift 2
    local entry rel want got part
    for entry in "$@"; do
        rel="${entry%%:*}"
        want="${entry#*:}"
        if [ -f "${dest}/${rel}" ] && [ "$(sha256sum "${dest}/${rel}" | cut -d' ' -f1)" = "${want}" ]; then
            continue
        fi
        mkdir -p "$(dirname "${dest}/${rel}")"
        part="${dest}/${rel}.part"
        if ! curl --fail --silent --show-error --location --output "${part}" "${base}/${rel}"; then
            rm -f "${part}"
            return 10
        fi
        got="$(sha256sum "${part}" | cut -d' ' -f1)"
        if [ "${got}" != "${want}" ]; then
            rm -f "${part}"
            echo "error: SHA-256 mismatch for ${rel}"
            echo "  expected ${want}"
            echo "  got      ${got}"
            return 1
        fi
        mv "${part}" "${dest}/${rel}"
        echo "${rel}: verified"
    done
    return 0
}

fetch_set "${JSMOLKA_BASE}" "${ROOT}/jsmolka" "${JSMOLKA_FILES[@]}"
rc=$?
if [ ${rc} -eq 0 ]; then
    fetch_set "${FUZZARM_BASE}" "${ROOT}/fuzzarm" "${FUZZARM_FILES[@]}"
    rc=$?
fi
case ${rc} in
    0)  echo "GBA test ROMs present and verified: ${ROOT}" ;;
    10) echo "could not download the GBA test ROMs (offline?). The GBA ROM tests will be skipped."; exit 0 ;;
    *)  exit 1 ;;
esac
