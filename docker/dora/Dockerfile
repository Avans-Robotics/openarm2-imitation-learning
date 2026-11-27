# OpenArm data collection (dora-rs): KER leader -> pedestal followers + UI/recorder.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    UV_LINK_MODE=copy \
    UV_PYTHON_DOWNLOADS=never

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential python3.12-dev python3.12-venv git ca-certificates curl \
        libusb-1.0-0 usbutils can-utils iproute2 libgl1 libglib2.0-0 \
        cmake pkg-config software-properties-common gpg-agent && \
    add-apt-repository -y ppa:openarm/main && apt-get update && \
    apt-get install -y --no-install-recommends libopenarm-can-dev openarm-can-utils && \
    rm -rf /var/lib/apt/lists/*

COPY --from=ghcr.io/astral-sh/uv:0.9.5 /uv /uvx /usr/local/bin/

WORKDIR /opt/dora-openarm-data-collection
# Build context is the dora-openarm-data-collection checkout (with submodules).
COPY . .
RUN uv sync --locked --python /usr/bin/python3.12

# Local patches to the upstream nodes (docker/dora/patches, passed in as the
# `patches` build context): e.g. a live camera preview in the UI.
COPY --from=patches *.patch /tmp/patches/
RUN for p in /tmp/patches/*.patch; do echo "applying $p"; git apply -v "$p"; done

ENV VIRTUAL_ENV=/opt/dora-openarm-data-collection/.venv \
    PATH="/opt/openarm-bin:/opt/dora-openarm-data-collection/.venv/bin:${PATH}" \
    LEADER=ker
# ROBOT is chosen by run-ker-teleop (pedestal-zed when a ZED is plugged in).

CMD ["bash"]
