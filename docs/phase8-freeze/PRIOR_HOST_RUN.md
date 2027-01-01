# Bu makinedeki önceki Faz 8 koşusu

Bu kayıt bağımsız tekrar değildir. Independently verified `hayır`dır. Faz 8 `accepted` değildir.

Kaynak commit: `085cd389c17962c1203c842ce22720c780cea1fa`

| Kontrol | Bu makine sonucu |
| --- | --- |
| collector_ipc | PASS — 8/8; ignored kurulu kontrol ayrıca geçti |
| Clippy | PASS |
| Senaryo 5 birim testleri | PASS — 4/4 |
| Qwen doğru pencere doğrulaması | PASS — task `96dc02e3-8439-4b06-a491-e1c0ccf6905d`, `Verified`, çıkış 0, 2027-01-01T14:37:22+03 |
| Yanlış pencere doğrulaması | PASS — task `03aadd2c-6b49-4509-aaec-217a92b68964`, `Failed`, çıkış 2 |
| Modelin yanlış pencere iddiası | PASS — task `445bebd9-cd12-48aa-9c54-ab001aa94f4a`, `Failed`, çıkış 2 |
| 302 saniye sonra eski GUI kanıtı | PASS — 2027-01-01T14:42:50+03, `Failed`, `verified_success=false` |
| Başka task_id ile kanıt kullanımı | PASS — `NotImplemented` / yeniden yazımda `Failed` |
| Hash bütünlüğü bozulması | PASS — `Failed`, `kanıt hash bütünlüğü bozulmuş` |
| Model/dış JSON kanıtı | PASS — ingest reddedildi |
| Kurulu collector UID izolasyonu | PASS — UID 1000 health; UID 0 ve 994 güvenlik reddi; nobody soket izni |
| Boş allowlist, kurulu daemon | PASS — 2027-01-01T14:31:45+03, PID `1869716`, çıkış 64, soket yok, unit geri yüklendi |
| GitHub CI | PASS — https://github.com/gkhnkaraoglan7/Maraton/actions/runs/53132366204 |
| Bağımsız tekrar | Bekleniyor |

Doğru pencere satırında ilk deneme modelin `C:/Users/Public/Desktop` tekrarından doğrulama öncesi `Failed` oldu. İkinci deneme `Verified` üretti. Model cevabı “pencere yok” dese de `Verified` bağımsız GUI kanıtına dayanır.

Ham kayıtlar bu makinede `/tmp/maraton-p8-accept/p8-r4/` altındadır. `/tmp` kalıcı depo değildir. Bağımsız tekrarlayıcı kendi kaydını üretir.
