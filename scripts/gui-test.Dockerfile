# Build with docker build -t blueberry-gui-test - < scripts/gui-test.Dockerfile
# Run in a fresh container per terminal. See docs/validation/p7-desktop.md.
FROM ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get -o Acquire::Retries=4 -o APT::Update::Error-Mode=any update && \
    apt-get -y --no-install-recommends -o Acquire::Retries=4 install \
      zsh git python3 python3-pil xvfb xauth xdotool xclip dbus-x11 gnome-terminal \
      konsole kitty fonts-dejavu-core fonts-noto-cjk x11-utils x11-xserver-utils \
      openbox libgl1-mesa-dri
ENV LIBGL_ALWAYS_SOFTWARE=1 GDK_BACKEND=x11 QT_QPA_PLATFORM=xcb NO_AT_BRIDGE=1
