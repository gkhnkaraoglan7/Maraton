"""MARATON giriş noktası.

Bu fazda ajan, API sunucusu, model istemcisi veya araç çalıştırılmaz.
"""

from __future__ import annotations


def main() -> int:
    """İskeletin çalışır ajan olmadığını bildirir ve çıkar."""
    print(
        "MARATON 0.1.0 iskeleti hazır. "
        "Karar döngüsü, model bağlantısı ve araç yürütme bu fazda yoktur."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
