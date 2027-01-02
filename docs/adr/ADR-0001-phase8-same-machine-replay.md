# ADR-0001 — Faz 8 bağımsız tekrar: aynı makinede temiz replay

Tarih: 2027-01-01  
Durum: önerildi  
İlgili faz: Faz 8  
Bu belge tarihsel dondurma paketini değiştirmez.

## Bağlam

Faz 8 kodu ve kapanış kriterleri `085cd389c17962c1203c842ce22720c780cea1fa` üzerinde dondurulmuştur. Dondurulmuş tablo `docs/phase8-freeze/CRITERIA.md` içindedir. Satır 14 şöyle der:

> Bu tablo, paketi yazmayan tarafça yeniden koşulur ve tüm zorunlu satırlar geçer.  
> Kalma: aynı ajanın tekrarı bu satırı geçirmez.

`docs/phase8-freeze/README.md` ayrıca “bu paketi yazan ajan olmamalıdır” der. `docs/VERIFICATION.md` bağımsız ortam ve bağımsız inceleme dilini kullanır.

Bu dondurulmuş metinlerde **başka bilgisayar** şartı yoktur. Şart, paketi yazmayan tarafın yeniden koşmasıdır.

Kullanıcının açık tercihi:

- Aynı bilgisayarda çalışan MARATON doğrulaması için başka bilgisayar zorunlu değildir.
- Aynı doğrulama için başka insan operatör zorunlu değildir.
- Bağımsız doğrulama, başka insanın aynı testi çalıştırması anlamına gelmek zorunda değildir.

Bu tercih 2027-01-01 tarihinde kayda geçmiştir. `docs/phase8-freeze/` altındaki orijinal kriterler sessizce değiştirilmez. Bu ADR, dondurulmuş satır 14 ile önerilen aynı-makine tekrar kabulü arasındaki farkı açıkça belgeler.

## Karar

Faz 8 için önerilen tekrar kabulü şudur:

Aynı makinede, ayrı temiz süreç, yeni evidence/output dizini, önceki koşunun çıktısını kullanmayan replay, ayrı doğrulama komutu ve doğrulanabilir hash/sonuç kaydı ile tekrarlanabilirlik sağlanabilir.

Bu öneri dondurulmuş `CRITERIA.md` satır 14’ün yerine geçmez. Satır 14 ancak ayrı bir kabul incelemesinde, kullanıcı onayıyla ve yeni bir kayıtla değiştirilebilir. Faz 8 ürün kodu ve dondurulmuş testler bu ADR ile değişmez.

## Mevcut dondurulmuş kriter

| Kalem | Dondurulmuş kural |
| --- | --- |
| Ürün ağacı | `085cd38` ile aynı `rust/`, `src/`, `tests/`, `deploy/`, `config/`, `.github/` |
| Satır 14 geçme | Tablo, paketi yazmayan tarafça yeniden koşulur |
| Satır 14 kalma | Aynı ajanın tekrarı satırı geçirmez |
| Tekrarlayıcı | Paketi yazan ajan olmamalıdır |
| Sonuç | `INDEPENDENT_RETEST_PASS` hâlâ `accepted` değildir |
| Başka bilgisayar | Metinde zorunlu değildir |
| Başka insan | Metinde ayrı insan şartı “paketi yazmayan taraf” olarak durur |

## Önerilen aynı-makine tekrar kabulü

Aşağıdaki koşulların tümü sağlanmalıdır. Biri eksikse tekrar `INDEPENDENT_RETEST_INCOMPLETE` veya `INDEPENDENT_RETEST_FAIL` kalır; geçmiş sayılmaz.

1. **Ayrı temiz süreç.** Replay, önceki sohbet veya önceki `maraton` sürecinin bellek içi durumunu kullanmaz. Yeni CLI/süreç başlatılır.
2. **Yeni evidence ve output dizini.** Replay, önceki koşunun `/tmp` veya çalışma dizini çıktısını okuyarak PASS üretmez. Yeni dizin oluşturulur ve kayda yazılır.
3. **Önceki koşunun çıktısını kullanmayan replay.** Hash, `task_id`, screenshot ve CLI JSON yeni koşudan gelir. Eski kayıt kopyalanmaz.
4. **Ayrı doğrulama komutu.** Replay, kabul tablosundaki kontrolleri kendi komutlarıyla yeniden çalıştırır. Önceki log tek başına kanıt değildir.
5. **Doğrulanabilir hash ve sonuç kaydı.** Kaynak SHA, CLI hash, collector hash, komut, çıkış kodu, zaman damgası ve sonuç kodu yazılır.
6. **Ürün kodu değişmez.** Replay sırasında `rust/`, `src/`, `tests/`, `deploy/`, `config/` ve `.github/` dondurulmuş ağaçla aynı kalır.
7. **GNOME/Wayland, kurulu collector/broker ve yerel Qwen3.5-9B** dondurulmuş önkoşullar olarak durur.
8. **Root gereken adım** varsa operatör kendi parolasını yönetici istemine girer. Parola sohbete yazılmaz. Bu, başka bilgisayar şartı değildir.

## Fark

| Konu | Dondurulmuş satır 14 | Bu ADR önerisi |
| --- | --- | --- |
| Başka bilgisayar | Zorunlu değil | Zorunlu değil; kullanıcı tercihi olarak da zorunlu değil |
| Başka insan / paketi yazmayan taraf | Zorunlu | Kullanıcı başka operatör istemiyor |
| Aynı ajan tekrarı | Satır 14’ü geçirmez | Aynı makinede temiz süreç + yeni dizin + ayrı komut + hash kaydı yeterli sayılır |
| Önceki koşu kaydı | Bağımsız tekrar değildir | Hâlâ bağımsız tekrar değildir; yeni koşu gerekir |
| Faz 8 `accepted` | Otomatik değildir | Bu ADR ile otomatik olmaz |

Kullanıcı tercihi burada açıkça kaydedilir: aynı bilgisayarda çalışan MARATON için başka bilgisayar veya başka operatör istenmez.

## Sonuçların anlamı

- Bu ADR `docs/phase8-freeze/` dosyalarını değiştirmez.
- Bu ADR Faz 8’i `accepted` veya `live_verified` yapmaz.
- Bu ADR Faz 8 ürün koduna dokunmaz.
- Dondurulmuş satır 14, kabul incelemesi bu ADR’yi onaylayana kadar tarihsel kural olarak durur.
- Kabul incelemesi bu öneriyi reddederse dondurulmuş satır 14 geçerliliğini korur.

## Açık karar

Satır 14’ün “paketi yazmayan taraf” şartının bu ADR ile değiştirilip değiştirilmeyeceği ayrı bir kabul kararıdır. Bu belge o kararı vermez; farkı ve kullanıcı tercihini kaydeder.
