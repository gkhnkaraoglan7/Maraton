"""MARATON giriş noktası.

Bu fazda ajan, API sunucusu, model istemcisi veya araç yürütme yoktur.
"""

from __future__ import annotations


def main() -> int:
    """Güvenlik iskeletinin çalışır ajan olmadığını bildirir ve çıkar."""
    print(
        "MARATON 0.1.0: Policy Engine, Tool Gateway ve bellek motoru hazır. "
        "Karar döngüsü, model bağlantısı ve araç yürütme yoktur."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
