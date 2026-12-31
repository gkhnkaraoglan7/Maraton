# MARATON Model Client

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 6 ModelClient durumunu yansıtır. Kod, test ve canlı doğrulama ayrıdır. Mock HTTP testi canlı llama.cpp doğrulaması değildir.

## Tek model

Tek ana model yerel `Qwen3.5-9B` `Q4_K_M`'dir. Kaynak `config/models.toml` dosyasıdır. Cloud API yoktur. Fallback yoktur. `allow_cloud` veya `allow_fallback` true ise istemci oluşturulmaz. Endpoint yalnızca loopback olabilir.

Üretim Core `OpenAiCompatibleClient` kullanır. Model kimliği `/v1/models` üzerinden `Qwen3.5-9B` olarak doğrulanır. Kimlik uyuşmazsa `ModelUnavailable` döner.

## Yetenekler

| Yetenek | Durum |
| --- | --- |
| Yerel llama.cpp bağlantısı | implemented, tested; canlı bağlantı bu belgede kapanış değildir |
| Streaming | implemented, tested |
| Tool-call delta assembly | implemented, tested |
| Bozuk JSON reddi | implemented, tested |
| Timeout | implemented, tested |
| Cancellation | implemented, tested |
| Retry (aynı yerel uç) | implemented, tested |
| Context overflow | implemented, tested |
| Kesilmiş çıktı (`finish_reason=length`) nihai cevap değildir | implemented |
| ModelUnavailable | implemented, tested |
| Cloud fallback | yok |

Python `src/maraton/model` üretim istemcisi değildir. Görev yürütmesi Rust Core üzerindedir.

Faz 6 `live_verified` kapanışı bu belgede otomatik yapılmaz.
