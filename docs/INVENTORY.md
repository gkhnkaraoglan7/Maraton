# MARATON Envanter

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge 1 Ocak 2027 tarihinde bu makinede `scripts/measure_inventory.py` ile ölçülen çalışma ortamını kaydeder. Envanter Faz 0 kanıtıdır; faz kapanışı, `live_verified` veya `accepted` iddiası değildir. Ölçüm betiği üretim karar yoluna girmez.

Ölçüm iki kez çalıştırıldığında zorunlu alanlar aynı sonucu vermelidir. Belge ile canlı ölçüm `tests/unit/test_inventory.py` tarafından eşlenir.

## Donanım

| Kalem | Ölçülen değer |
| --- | --- |
| Makine | laptop, hostname `gokhan` |
| İşletim sistemi | Ubuntu 26.04.1 LTS, çekirdek 7.0.0-56-generic, x86-64 |
| CPU | 13th Gen Intel(R) Core(TM) i7-13620H |
| RAM | 15279648 kB toplam |
| Swap | 4194300 kB |
| GPU | NVIDIA GeForce RTX 4050 Laptop GPU, 6141 MiB, sürücü 620.85.02 |
| Disk | /dev/nvme0n1p2 468G |

## Çalışma zamanı

| Kalem | Ölçülen değer |
| --- | --- |
| Python | 3.14.4 |
| Rust | rustc 1.101.0, cargo 1.101.0 |
| Firefox | Mozilla Firefox 162.0 |
| geckodriver | 0.37.1 |
| Model dosyası | `/home/gokhan/.local/share/maraton/models/Qwen3.5-9B/Qwen3.5-9B-Q4_K_M.gguf` (5.8G) |
| Model sunucusu | yerel `llama-server`, `http://127.0.0.1:8080/v1`, kimlik `Qwen3.5-9B`, `ftype` `Q4_K - Medium` |

Model dosyası yeniden indirilmedi. Cloud API yoktur.

## Üretim çağrı zinciri

`python -m maraton` karar vermez; Rust `maraton` CLI'yi başlatır. Core Qwen3.5-9B çağırır, Gateway Policy uygular, Executor çalıştırır, Verification Engine bağımsız kanıt ister.

Python Policy, Memory ve Gateway referans katmandır. Python Verification istemcisi Rust FFI üzerinden çalışır.

## Bilinçli sınırlar

- Salt okunur GUI gözlem collector'ı Faz 8 kapsamındadır. Mouse, klavye ve Computer Use Faz 12 kapsamındadır; `phase_12_dependency`.
- API sunucusu `not_implemented`.
- Host kontrolü kapalıdır.
- Faz 12 başlatılmadı.
