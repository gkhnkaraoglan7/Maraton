# Faz 8 dondurma ve bağımsız tekrar paketi

Bu paket Faz 8 kodunu ve kabul kriterlerini dondurur. Yeni özellik, kod değişikliği veya yeni test eklemez. Faz 8 `accepted` veya `live_verified` değildir. Independently verified bu paketin hazırlanmasıyla işaretlenmez.

Dondurulan ürün commit: `085cd389c17962c1203c842ce22720c780cea1fa`

Bu commit üzerindeki GitHub CI: https://github.com/gkhnkaraoglan7/Maraton/actions/runs/53132366204 (`success`)

## Bu paketin amacı

Bağımsız bir tekrarlayıcı, aynı kabul kriterlerini kendi koşusuyla yeniden üretir. Aynı ajanın, aynı sohbetin veya bu paketi yazan tarafın tekrarı Independently verified sayılmaz.

Bağımsız tekrar başarılı olursa Faz 8 nihai kabul incelemesine geçilebilir. Başarısız olursa yalnızca kanıtlanan açık düzeltilir. Dondurma, başarısız tekrarı gizlemek için kullanılmaz.

## Paket içeriği

| Dosya | Görev |
| --- | --- |
| [FREEZE.md](FREEZE.md) | Dondurulan kod, host kimliği ve yasaklar |
| [CRITERIA.md](CRITERIA.md) | Dondurulmuş kabul kriterleri ve geçme/kalma kuralları |
| [REPLAY.md](REPLAY.md) | Bağımsız tekrar komutları ve kayıt alanları |
| [PRIOR_HOST_RUN.md](PRIOR_HOST_RUN.md) | Bu makinedeki önceki koşu; bağımsız tekrar değildir |
| [RESULTS_TEMPLATE.md](RESULTS_TEMPLATE.md) | Bağımsız tekrarlayıcının dolduracağı tablo |
| [helpers/](helpers/) | Tekrar için yardımcı betikler; ürün testi değildir |

## Kim çalıştırır

Tekrarlayıcı:

- Bu paketi yazan ajan olmamalıdır.
- Kendi GNOME/Wayland oturumunda, kurulu collector/broker ve yerel Qwen3.5-9B ile çalışmalıdır.
- Root gereken adımlarda kendi parolasını `pkexec` veya eşdeğer yönetici istemine girer. Parola sohbete yazılmaz.
- Her satır için komut, çıkış kodu, zaman damgası, hash ve varsa `task_id` kaydeder.

## Karar sırası

1. Dondurulan SHA checkout edilir. Kod ve test değiştirilmez.
2. [CRITERIA.md](CRITERIA.md) satırları [REPLAY.md](REPLAY.md) ile koşulur.
3. Tüm zorunlu satırlar geçerse sonuç `INDEPENDENT_RETEST_PASS` olur. Bu hâlâ `accepted` değildir.
4. Herhangi bir zorunlu satır kalırsa sonuç `INDEPENDENT_RETEST_FAIL` olur. Yalnızca o açık düzeltilir.
5. Nihai kabul incelemesi, bağımsız tekrar geçtikten sonra ayrı yapılır.
