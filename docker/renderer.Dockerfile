# VisualCI's renderer: the pinned environment every document is rasterized in. Everything that can change a pixel is
# pinned here (Debian release, Java, PDFBox and its image plugins, MuPDF, fonts), and the image's version is part of
# every render cache key, so a change to this file means fresh renders and, where pixels move, a review.
#
# Debian's packages come from snapshot.debian.org at DEBIAN_SNAPSHOT, not the live archive, so a rebuild (an edit to
# this file, the renderer's code or the toolchain) installs the same fonts, MuPDF, Java and libraries byte for byte.
# Unlike the app image, the renderer doesn't take Debian's security updates on every build: they can move pixels, and
# every customer's baselines with them. Move the date on purpose, with a renderer.version bump and a check of renders.
# 20261204T051600Z installs the same versions as production's renderer at version 1 (its apt layer was built on 4 Dec
# 2026 and cached since). The runtime stage upgrades too: `apt-get install` alone leaves the base image's own packages
# (libzstd1, passwd) at the base image's versions, missing that snapshot's security fixes (sc-9674).
#
# LibreOffice (Writer, Calc and Impress, without their windows) converts Office documents (DOCX, XLSX, PPTX, ODT, ODS,
# ODP) to the PDF the renderer draws (sc-12360). It comes from the same snapshot, so it's pinned like the rest.
#
# PDFBox matches DocSpring's document worker: 3.0.8 with TwelveMonkeys 3.15.3 JPEG support and JAI Image I/O 1.4.0
# (JPEG 2000), Java 21, Noto and Liberation fonts.

ARG DEBIAN_SNAPSHOT=20261204T051600Z
# glibc alone from a later snapshot, for CVE-2026-136270 (9 Dec 2026): the rest stays at DEBIAN_SNAPSHOT, so only libc6
# and libc-bin move. libm is in libc6, so the pixels were checked: 145 pages of 31 PDFs (pdf.js's test PDFs and this
# repository's fixtures), drawn by PDFBox and MuPDF at 144 dpi, came out byte for byte the same as with deb13u5, so the
# renderer version stayed (a bump would draw every customer's PDFs again for nothing).
ARG LIBC_SNAPSHOT=20261208T173612Z
ARG LIBC_VERSION=2.41-12+deb13u6
# libdbus alone from a later snapshot, for CVE-2026-143951 (fixed in 1.16.6-0+deb13u1, 8 Dec 2026). Only LibreOffice
# loads it, so it can't move a PDF's pixels.
ARG DBUS_SNAPSHOT=20261208T175404Z
ARG DBUS_VERSION=1.16.6-0+deb13u1
# passwd and login.defs alone from a later snapshot, for CVE-2026-150246 (fixed in 1:4.17.5-0+deb13u1, 15 Dec 2026).
# They manage users and passwords, and nothing that draws a page reads them, so the pixels can't move and the renderer
# version stays.
ARG SHADOW_SNAPSHOT=20261215T210359Z
ARG SHADOW_VERSION=1:4.17.5-0+deb13u1

FROM rust:1.100.1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p visualci-renderer

# The binary the runtime image takes. CI builds it with its compile cache, in this same rust image, and passes it in as
# the named build context `bin` (docker build --build-context bin=<dir>), which replaces this stage: the build stage
# above then doesn't run. A plain docker build compiles it here.
FROM scratch AS bin
COPY --from=build /src/target/release/visualci-renderer /visualci-renderer

# PDFBox and its image plugins, each checked against a pinned SHA-256, and VisualCI's rasterizer (docker/renderer),
# compiled against them with the JDK of the same Debian release as the runtime's JRE. Each jar comes from Maven Central,
# or from Google's mirror of it when Maven Central refuses (it answers 429 to busy CI runners): the pinned SHA-256 makes
# both sources the same bytes. curl retries each source with backoff, honouring Retry-After.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS pdfbox
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
ARG PDFBOX_VERSION=3.0.8
ARG PDFBOX_SHA256=f6b3a80c39747ff0ef5d06708bc03882152403de58dbef4a1fbffbee568eceb1
ARG TWELVE_MONKEYS_VERSION=3.15.3
ARG TM_IMAGEIO_CORE_SHA256=14d96b09384c48484b376127a0338f66875e94a67c99a3e94440a724bf1e0f09
ARG TM_IMAGEIO_METADATA_SHA256=24cdb4d24b3711026a220fc1c20557c82933662967803faada7c021d7caf6ff5
ARG TM_IMAGEIO_JPEG_SHA256=91996d60eff6904bb2291bf01e0554b85a9f35060ffc85f2aeaddf62a589b4f3
ARG TM_COMMON_LANG_SHA256=24454ab8b23d8aaf54bb3a54e2187fdb5d96561905157852bdf75dddb730f426
ARG TM_COMMON_IO_SHA256=f5a164b4868ccef6baee5139d99b1b299fcc8f809dec882435b9a8fd61d473d3
ARG TM_COMMON_IMAGE_SHA256=702f6edcbc91046c8a41c15d3a35e19aa3196536507169654370e3467e48c481
ARG JAI_IMAGEIO_VERSION=1.4.0
ARG JAI_IMAGEIO_CORE_SHA256=8ad3c68e9efffb10ac87ff8bc589adf64b04a729c5194c079efd0643607fd72a
ARG JAI_IMAGEIO_JPEG2000_SHA256=07fb6e3a3040122b846c5e52520033175c3251e2ec8830df82f87cb21f388bb1
ARG DEBIAN_SNAPSHOT
RUN printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian/${DEBIAN_SNAPSHOT}" 'Suites: trixie trixie-updates' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' '' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${DEBIAN_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/debian.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends ca-certificates curl openjdk-21-jdk-headless \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /opt/pdfbox
RUN set -eu; mkdir -p libs; \
    fetch() { \
      path="$1"; out="$2"; sha256="$3"; \
      for mirror in https://repo1.maven.org/maven2 https://maven-central.storage-download.googleapis.com/maven2; do \
        if curl -fsSL --retry 5 --retry-connrefused --retry-max-time 120 -o "$out" "${mirror}/${path}" \
          && echo "${sha256}  ${out}" | sha256sum -c --quiet -; then return 0; fi; \
        echo "couldn't get ${path} from ${mirror}" >&2; rm -f "$out"; \
      done; \
      return 1; \
    }; \
    fetch "org/apache/pdfbox/pdfbox-app/${PDFBOX_VERSION}/pdfbox-app-${PDFBOX_VERSION}.jar" pdfbox-app.jar "$PDFBOX_SHA256"; \
    tm="com/twelvemonkeys"; v="$TWELVE_MONKEYS_VERSION"; \
    fetch "$tm/imageio/imageio-core/$v/imageio-core-$v.jar" libs/imageio-core.jar "$TM_IMAGEIO_CORE_SHA256"; \
    fetch "$tm/imageio/imageio-metadata/$v/imageio-metadata-$v.jar" libs/imageio-metadata.jar "$TM_IMAGEIO_METADATA_SHA256"; \
    fetch "$tm/imageio/imageio-jpeg/$v/imageio-jpeg-$v.jar" libs/imageio-jpeg.jar "$TM_IMAGEIO_JPEG_SHA256"; \
    fetch "$tm/common/common-lang/$v/common-lang-$v.jar" libs/common-lang.jar "$TM_COMMON_LANG_SHA256"; \
    fetch "$tm/common/common-io/$v/common-io-$v.jar" libs/common-io.jar "$TM_COMMON_IO_SHA256"; \
    fetch "$tm/common/common-image/$v/common-image-$v.jar" libs/common-image.jar "$TM_COMMON_IMAGE_SHA256"; \
    jai="com/github/jai-imageio"; v="$JAI_IMAGEIO_VERSION"; \
    fetch "$jai/jai-imageio-core/$v/jai-imageio-core-$v.jar" libs/jai-imageio-core.jar "$JAI_IMAGEIO_CORE_SHA256"; \
    fetch "$jai/jai-imageio-jpeg2000/$v/jai-imageio-jpeg2000-$v.jar" libs/jai-imageio-jpeg2000.jar "$JAI_IMAGEIO_JPEG2000_SHA256"
COPY docker/renderer/VisualciRender.java /tmp/render/
RUN javac --release 21 -Xlint:all -Werror -cp pdfbox-app.jar -d /tmp/render/classes /tmp/render/VisualciRender.java \
 && jar --create --date=2026-12-04T00:00:00Z --file libs/visualci-render.jar -C /tmp/render/classes .

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
ARG DEBIAN_SNAPSHOT
ARG LIBC_SNAPSHOT
ARG LIBC_VERSION
ARG DBUS_SNAPSHOT
ARG DBUS_VERSION
ARG SHADOW_SNAPSHOT
ARG SHADOW_VERSION
RUN printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian/${DEBIAN_SNAPSHOT}" 'Suites: trixie trixie-updates' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' '' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${DEBIAN_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/debian.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 upgrade -y \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends \
      ca-certificates curl openjdk-21-jre-headless mupdf-tools \
      fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-liberation fonts-dejavu-core \
      fontconfig libreoffice-writer-nogui libreoffice-calc-nogui libreoffice-impress-nogui \
 && printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${LIBC_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/libc.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends --only-upgrade \
      "libc6=${LIBC_VERSION}" "libc-bin=${LIBC_VERSION}" \
 && rm /etc/apt/sources.list.d/libc.sources \
 && printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${DBUS_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/dbus.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends --only-upgrade "libdbus-1-3=${DBUS_VERSION}" \
 && rm /etc/apt/sources.list.d/dbus.sources \
 && printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${SHADOW_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/shadow.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends --only-upgrade \
      "passwd=${SHADOW_VERSION}" "login.defs=${SHADOW_VERSION}" \
 && rm /etc/apt/sources.list.d/shadow.sources \
 && rm -rf /var/lib/apt/lists/*
COPY --from=pdfbox /opt/pdfbox /opt/pdfbox

# The same JVM flags as DocSpring's document worker (one core per run, C1 only, headless), plus a heap of 60% of the
# container's memory: the JVM's default quarter (256 MB of a 1 GiB limit) runs out on PDFs with large images. Not
# more: at 70% one of DocSpring's PDFs took a 1 GiB renderer pod to 841 MiB, and gVisor's sandbox needs the rest.
RUN printf '%s\n' '#!/bin/sh' \
      'exec java -XX:MaxRAMPercentage=60 -XX:ActiveProcessorCount=1 -XX:TieredStopAtLevel=1 -XX:CICompilerCount=1 -XX:-BackgroundCompilation \
        -Djava.awt.headless=true -Dsun.java2d.cmm=sun.java2d.cmm.kcms.KcmsServiceProvider \
        -Dpdfbox.fontcache=/opt/pdfbox \
        -cp "/opt/pdfbox/pdfbox-app.jar:/opt/pdfbox/libs/*" "$@"' \
      > /usr/local/bin/pdfbox-java \
 && printf '%s\n' '#!/bin/sh' 'exec pdfbox-java org.apache.pdfbox.tools.PDFBox "$@"' > /usr/local/bin/pdfbox \
 && printf '%s\n' '#!/bin/sh' 'exec pdfbox-java VisualciRender "$@"' > /usr/local/bin/pdfbox-render \
 && chmod +x /usr/local/bin/pdfbox-java /usr/local/bin/pdfbox /usr/local/bin/pdfbox-render \
 && fc-cache -f \
 && pdfbox version \
 && soffice --version \
 && printf '%s\n' '%PDF-1.4' '1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj' '2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj' \
      '3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj' \
      '4 0 obj<</Length 44>>stream' 'BT /F1 24 Tf 20 100 Td (Font cache) Tj ET' 'endstream endobj' \
      '5 0 obj<</Type/Font/Subtype/TrueType/BaseFont/Arial>>endobj' 'trailer<</Root 1 0 R>>' '%%EOF' > /tmp/warm.pdf \
 && pdfbox render -format png -dpi 20 -outputPrefix /tmp/warm --input /tmp/warm.pdf \
 && test -s /opt/pdfbox/.pdfbox.cache \
 && pdfbox-render -format png -dpi 20 -outputPrefix /tmp/warm-tool --input /tmp/warm.pdf \
 && test -s /tmp/warm-tool-1.png \
 && rm -f /tmp/warm* \
 && useradd --uid 10001 --create-home renderer \
 && chown -R renderer /opt/pdfbox

COPY --from=bin /visualci-renderer /usr/local/bin/visualci-renderer
# Bump docker/renderer.version whenever anything above changes pixels: it's part of every render cache key.
ARG RENDERER_VERSION
RUN test -n "$RENDERER_VERSION"
USER renderer
ENV PDFBOX_CMD=pdfbox-render VISUALCI_HEARTBEAT_FILE=/tmp/heartbeat VISUALCI_RENDERER_VERSION=${RENDERER_VERSION}
ENTRYPOINT ["/usr/local/bin/visualci-renderer"]
