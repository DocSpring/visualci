# VisualCI's renderer: the pinned environment every document is rasterized in. Everything that can change a pixel is
# pinned here (Debian release, Java, PDFBox and its image plugins, MuPDF, fonts), and the image's version is part of
# every render cache key, so a change to this file means fresh renders and, where pixels move, a review.
#
# Debian's packages come from snapshot.debian.org at DEBIAN_SNAPSHOT, not the live archive, so a rebuild (an edit to
# this file, the renderer's code or the toolchain) installs the same fonts, MuPDF, Java and libraries byte for byte.
# Unlike the app image, the renderer doesn't take Debian's security updates on every build: they can move pixels, and
# every customer's baselines with them. Move the date on purpose, with a renderer.version bump and a check of renders
# (sc-9674 for the security updates). 20261204T051600Z installs the same versions as production's renderer at version 1
# (its apt layer was built on 4 Dec 2026 and cached since).
#
# PDFBox matches DocSpring's document worker: 3.0.8 with TwelveMonkeys 3.15.3 JPEG support and JAI Image I/O 1.4.0
# (JPEG 2000), Java 21, Noto and Liberation fonts.

ARG DEBIAN_SNAPSHOT=20261204T051600Z

FROM rust:1.99.1-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p visualci-renderer

# The binary the runtime image takes. CI builds it with its compile cache, in this same rust image, and passes it in as
# the named build context `bin` (docker build --build-context bin=<dir>), which replaces this stage: the build stage
# above then doesn't run. A plain docker build compiles it here.
FROM scratch AS bin
COPY --from=build /src/target/release/visualci-renderer /visualci-renderer

# PDFBox and its image plugins, checked against pinned SHA-256s, and VisualCI's rasterizer (docker/renderer), compiled
# against them with the JDK of the same Debian release as the runtime's JRE. TwelveMonkeys jars are checked against
# Maven Central's published SHA-1s (fetched over TLS from the same host).
FROM debian:trixie-slim AS pdfbox
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
ARG PDFBOX_VERSION=3.0.8
ARG PDFBOX_SHA256=f6b3a80c39747ff0ef5d06708bc03882152403de58dbef4a1fbffbee568eceb1
ARG TWELVE_MONKEYS_VERSION=3.15.3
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
    curl -fsSL -o pdfbox-app.jar "https://repo1.maven.org/maven2/org/apache/pdfbox/pdfbox-app/${PDFBOX_VERSION}/pdfbox-app-${PDFBOX_VERSION}.jar"; \
    echo "${PDFBOX_SHA256}  pdfbox-app.jar" | sha256sum -c -; \
    for a in imageio/imageio-core imageio/imageio-metadata imageio/imageio-jpeg common/common-lang common/common-io common/common-image; do \
      name=$(basename $a); url="https://repo1.maven.org/maven2/com/twelvemonkeys/${a}/${TWELVE_MONKEYS_VERSION}/${name}-${TWELVE_MONKEYS_VERSION}.jar"; \
      curl -fsSL -o "libs/${name}.jar" "$url"; \
      echo "$(curl -fsSL "${url}.sha1")  libs/${name}.jar" | sha1sum -c -; \
    done; \
    curl -fsSL -o libs/jai-imageio-core.jar "https://repo1.maven.org/maven2/com/github/jai-imageio/jai-imageio-core/${JAI_IMAGEIO_VERSION}/jai-imageio-core-${JAI_IMAGEIO_VERSION}.jar"; \
    echo "${JAI_IMAGEIO_CORE_SHA256}  libs/jai-imageio-core.jar" | sha256sum -c -; \
    curl -fsSL -o libs/jai-imageio-jpeg2000.jar "https://repo1.maven.org/maven2/com/github/jai-imageio/jai-imageio-jpeg2000/${JAI_IMAGEIO_VERSION}/jai-imageio-jpeg2000-${JAI_IMAGEIO_VERSION}.jar"; \
    echo "${JAI_IMAGEIO_JPEG2000_SHA256}  libs/jai-imageio-jpeg2000.jar" | sha256sum -c -
COPY docker/renderer/VisualciRender.java /tmp/render/
RUN javac --release 21 -Xlint:all -Werror -cp pdfbox-app.jar -d /tmp/render/classes /tmp/render/VisualciRender.java \
 && jar --create --date=2026-12-04T00:00:00Z --file libs/visualci-render.jar -C /tmp/render/classes .

FROM debian:trixie-slim
ARG DEBIAN_SNAPSHOT
RUN printf '%s\n' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian/${DEBIAN_SNAPSHOT}" 'Suites: trixie trixie-updates' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' '' \
      'Types: deb' "URIs: http://snapshot.debian.org/archive/debian-security/${DEBIAN_SNAPSHOT}" 'Suites: trixie-security' \
      'Components: main' 'Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg' 'Check-Valid-Until: no' \
      > /etc/apt/sources.list.d/debian.sources \
 && apt-get -o Acquire::Retries=5 update \
 && apt-get -o Acquire::Retries=5 install -y --no-install-recommends \
      ca-certificates curl openjdk-21-jre-headless mupdf-tools \
      fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-liberation fonts-dejavu-core \
      fontconfig \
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
