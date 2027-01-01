# Faz 8 dondurma kaydı

Tarih: 2027-01-01

Durum: kod ve kabul kriterleri donduruldu. Faz 8 `accepted` değildir. Faz 8 `live_verified` değildir. Independently verified `hayır`dır.

## Dondurulan kod

- Depo: `gkhnkaraoglan7/Maraton`
- Dal: `master`
- Commit: `085cd389c17962c1203c842ce22720c780cea1fa`
- Commit konusu: `Give parallel CLI tests unique models.toml directories so nanosecond collisions cannot mix mock ports.`
- GitHub CI: https://github.com/gkhnkaraoglan7/Maraton/actions/runs/53132366204
- CI sonucu: `success`

Dondurulan ürün ağacı bu SHA'dır. Paket belgeleri sonraki bir belge commit'inde durabilir. `rust/`, `src/`, `tests/`, `deploy/`, `config/` ve `.github/` altında `085cd38` ile fark varsa tekrar bu dondurmanın tekrarı sayılmaz. Tekrar sırasında ürün kodu, birim testi, bütünleşme testi ve CI iş akışı değiştirilmez.

## Dondurulan kabul ölçütü

Kabul ölçütü [CRITERIA.md](CRITERIA.md) içindeki tablodur. Tablo, 2027-01-01 değerlendirmesindeki Faz 8 kapanış satırlarıdır. Yeni satır eklenmez. Geçme eşiği düşürülmez.

Ölçüt özeti:

- Model iddiası kanıt değildir.
- `Verified` yalnızca bağımsız kanıtla üretilir.
- GUI gözlemi salt okunurdur; mouse, klavye ve Computer Use Faz 12'dedir.
- Boş collector allowlist fail-closed kalır.
- Ayrı UID izolasyonu kurulu daemon üzerinde durur.

## Bu makinedeki dondurma anı kimliği

Bu değerler dondurma anındaki host kaydıdır. Bağımsız tekrarlayıcı kendi ölçümünü yazar; bu tabloyu kopyalamaz.

| Öğe | Değer |
| --- | --- |
| Ölçüm zamanı | 2027-01-01T14:46:26+03:00 |
| Kurulu collector | `/usr/local/bin/maraton-gui-collector` |
| Collector SHA-256 | `78a9ce1918f59b3436ce7427bdc7ec48380dc831e3ca590837d412f85385aef7` |
| Release collector SHA-256 | `78a9ce1918f59b3436ce7427bdc7ec48380dc831e3ca590837d412f85385aef7` |
| Unit | `/etc/systemd/system/maraton-gui-collector.service` |
| Unit SHA-256 | `65456343ef101dfe55ba8089aa80c98b51e1b62b4be1000e6258e7b135033546` |
| Runtime SHA-256 | `fc14da9dfc5f826d0d124b3b29b6c7ab6799e5fbc8cbb99986fb2893f129924a` |
| Collector UID/GID | `994` / `972` |
| İstemci UID | `1000` |
| Soket | `/run/maraton-gui-collector/collector.sock` `0660` `maraton-collector:maraton-collector` |
| Daemon | `active`, PID `1869899`, `--allow-uid 1000` |
| Portal broker | `systemd --user` `active` |
| Debug CLI SHA-256 | `c78c3ddec44c38f42c1f50b5a392fc632b6ca8a2116bc21c59e531b5ba9394a0` |
| Qwen health | `{"status":"ok"}` `127.0.0.1:8080` |

Debug CLI hash'i yerel derlemeye bağlıdır. Bağımsız tekrar, kaynak SHA'nın `085cd38` olmasını ve CLI'nin bu ağaçtan üretilmesini doğrular. Kurulu collector hash'i, tekrar öncesi ve sonrası aynı kalmalıdır.

## Dondurma sırasında yapılmayacaklar

- Ürün kodu değişikliği
- Yeni test ekleme
- Kabul eşiğini gevşetme
- Faz 8'i `accepted` veya `live_verified` işaretleme
- Faz 9 veya Faz 12 başlatma
- Üretim localhost, allowlist, UID veya fail-closed korumasını zayıflatma
- Bu paketi yazan tarafın koşusunu Independently verified sayma

## Dondurma sonrası izin verilen iş

- Bağımsız tekrar
- Tekrar kaydı
- Tekrar başarısızsa yalnızca kanıtlanan açığın düzeltilmesi
- Tekrar başarılıysa ayrı nihai kabul incelemesi
