#!/usr/bin/env bash
# Host setup (once, needs sudo): let Docker containers use the NVIDIA GPU.
# Official steps: https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html
# Restarts Docker at the end, which stops running containers (openarm,
# openarm-dora): don't run it while a dataflow is driving the arms.
set -euo pipefail
nvidia-smi --query-gpu=name,driver_version --format=csv,noheader

curl -fsSL https://nvidia.github.io/libnvidia-container/gpgkey |
  sudo gpg --dearmor --yes -o /usr/share/keyrings/nvidia-container-toolkit-keyring.gpg
curl -fsSL https://nvidia.github.io/libnvidia-container/stable/deb/nvidia-container-toolkit.list |
  sed 's#deb https://#deb [signed-by=/usr/share/keyrings/nvidia-container-toolkit-keyring.gpg] https://#g' |
  sudo tee /etc/apt/sources.list.d/nvidia-container-toolkit.list >/dev/null
sudo apt-get update
sudo apt-get install -y nvidia-container-toolkit
sudo nvidia-ctk runtime configure --runtime=docker
sudo systemctl restart docker
echo "Done. Test:  docker run --rm --gpus all ubuntu nvidia-smi"
