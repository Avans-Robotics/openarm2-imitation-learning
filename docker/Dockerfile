# OpenArm 2.0 base image: CAN tools, zero-position calibration, Python driver,
# and the keyboard teleop script.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1

RUN apt-get update && \
    apt-get install -y --no-install-recommends software-properties-common gpg-agent ca-certificates && \
    add-apt-repository -y ppa:openarm/main && \
    apt-get update && \
    apt-get install -y --no-install-recommends \
        can-utils \
        iproute2 \
        kmod \
        openarm-can-utils \
        libopenarm-can-dev \
        python3-openarm-can \
        python3-numpy \
        python3-yaml \
        python3-pip && \
    rm -rf /var/lib/apt/lists/*

# Python driver (uses the apt-installed openarm_can bindings, hence --no-deps).
RUN pip3 install --no-cache-dir --break-system-packages --no-deps openarm-driver==0.5.1

COPY scripts/ /opt/openarm/scripts/
RUN chmod +x /opt/openarm/scripts/*
ENV PATH="/opt/openarm/scripts:${PATH}"

WORKDIR /opt/openarm
CMD ["bash"]
