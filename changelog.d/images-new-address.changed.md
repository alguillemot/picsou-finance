- **The Docker Compose files and the Helm chart pull the images from `ghcr.io/picsou-finance`.** Nothing to
  change: your data and settings stay, and an install that names `ghcr.io/cloeille` keeps receiving the new
  versions. If `PICSOU_TAG` names a version before 1.3.18, keep the Compose files of that version: it is not at
  the new address. The images already pulled from the old one stay on the disk until you remove them.
