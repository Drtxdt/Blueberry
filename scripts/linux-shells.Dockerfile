ARG BASE=ubuntu@sha256:9040fa528ca1bf83869d9572c53fa2047335e980ac5606774b369d3363d97591
FROM ${BASE}
ENV POWERSHELL_TELEMETRY_OPTOUT=1 POWERSHELL_UPDATECHECK=Off LANG=C.UTF-8
RUN if [ -f /etc/arch-release ]; then \
        echo 'Server = https://archive.archlinux.org/repos/2026/12/14/$repo/os/$arch' > /etc/pacman.d/mirrorlist && \
        for try in 1 2 3; do \
            timeout 600 pacman -Syu --disable-download-timeout --noconfirm --needed \
                python python-pyte zsh fish bash tmux git icu krb5 openssl binutils procps-ng && break; \
            [ "$try" -lt 3 ] || exit 1; \
        done; \
    else \
        export DEBIAN_FRONTEND=noninteractive; \
        apt-get -o Acquire::Retries=4 -o Acquire::http::Timeout=20 -o APT::Update::Error-Mode=any update && \
        apt-get -o Acquire::Retries=4 -o Acquire::http::Timeout=25 install -y --no-install-recommends \
        python3 python3-pyte zsh fish bash tmux git locales ca-certificates binutils procps \
        libgssapi-krb5-2 libstdc++6 zlib1g libgcc-s1 \
        "$(apt-cache pkgnames | grep -E '^libicu[0-9]+$' | sort -V | tail -1)"; \
    fi
ENV PATH="/opt/pwsh:${PATH}"
