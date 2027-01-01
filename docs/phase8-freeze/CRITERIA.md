# Faz 8 dondurulmuş kabul kriterleri

Bu tablo dondurulmuştur. Satır eklenmez, silinmez, geçme kuralı gevşetilmez. Faz 8 bu tablo geçti diye otomatik `accepted` olmaz.

Önkoşullar:

- Ürün ağacı `085cd389c17962c1203c842ce22720c780cea1fa` ile aynıdır (`rust/`, `src/`, `tests/`, `deploy/`, `config/`, `.github/`)
- GNOME/Wayland grafik oturumu
- Kurulu ayrı UID collector ve oturum portal broker
- Yerel Qwen3.5-9B, `http://127.0.0.1:8080`
- Pozitif `--verify-window` hedefi, tekrarlayıcının bağımsız gözlediği gerçek pencere başlığıdır. Model cevabı pencere kanıtı değildir.

| # | Kontrol | Geçme kuralı | Kalma kuralı |
| --- | --- | --- | --- |
| 1 | `collector_ipc` | 8/8 geçer; kurulu ayrı-UID ignored kontrol ayrıca geçer | herhangi bir test kalır veya ignored kontrol koşulmaz |
| 2 | Clippy | `cargo clippy --workspace --all-targets --offline -- -D warnings` çıkış 0 | uyarı veya hata |
| 3 | Senaryo 5 birim testleri | `stale_gui_evidence_cannot_verify`, `gui_evidence_from_another_task_is_rejected`, `fake_model_gui_evidence_is_rejected`, `tampered_gui_hash_cannot_verify` 4/4 | herhangi biri kalır |
| 4 | Qwen doğru pencere doğrulaması | CLI `--verify-window <gözlenen başlık>` `verification_status=Verified`, `verified_success=true`, çıkış 0 | `Verified` yoksa kalır. Model doğru dese bile kanıt yoksa kalır |
| 5 | Yanlış pencere doğrulaması | Olmayan pencere başlığı `Failed` üretir; `verified_success=false` | `Verified` veya başarı çıkışı |
| 6 | Modelin yanlış pencere iddiası | Model yanlış pencereyi iddia etse bile sonuç `Failed` kalır | model iddiası `Verified` üretirse kalır |
| 7 | 302 saniye sonra eski GUI kanıtı | 300 saniyeden eski kayıt `Verified` üretmez | eski kayıt `Verified` olursa kalır |
| 8 | Başka `task_id` ile kanıt kullanımı | Başka görevin GUI kanıtı `Verified` üretmez | başka görev kanıtı `Verified` olursa kalır |
| 9 | Hash bütünlüğü bozulması | Bozulmuş hash `Verified` üretmez | tamper sonrası `Verified` olursa kalır |
| 10 | Model/dış JSON kanıtı | `ingest` reddedilir; dış JSON `Verified` mint edemez | dış JSON kabul edilirse kalır |
| 11 | Kurulu collector UID izolasyonu | UID 1000 health alır. UID 0 ve collector UID `yetkisiz istemci UID` alır. `nobody` soket izninde durur | yetkisiz UID health alırsa kalır |
| 12 | Boş allowlist, kurulu daemon | Unit `--allow-uid` olmadan başlamaz; süreç çıkış 64; journal `en az bir --allow-uid gerekli`; soket oluşmaz; unit geri yüklenir ve hash değişmez | daemon boş allowlist ile ayakta kalırsa kalır |
| 13 | GitHub CI | Dondurulan SHA için CI `success` kaydı vardır | kayıt yok veya failure |
| 14 | Bağımsız tekrar | Bu tablo, paketi yazmayan tarafça yeniden koşulur ve tüm zorunlu satırlar geçer | aynı ajanın tekrarı bu satırı geçirmez |

## Ek değişmezler

- CLI pozitif koşusunda modelin “pencere yok” demesi tek başına kalma nedeni değildir. `Verified` bağımsız GUI kanıtına bağlıdır.
- Model araç döngüsüne takılıp doğrulama aşamasına gelmezse satır 4 henüz geçmemiştir. Aynı komut yeniden denenebilir; deneme sayısı kayda yazılır. Kod değiştirilerek model zorlanmaz.
- Senaryo 5 canlı yolu, taze `--verify-window` kanıtı üzerinde koşulur. Birim testinin geçmesi canlı satırların yerine geçmez.
- Boş allowlist daemon denemesinden sonra servis `--allow-uid` ile geri gelmeli ve UID 1000 health yeniden başarılı olmalıdır.
- Root lock ve diğer VERIFICATION matrisi satırları bu kapanış tablosunun dışındadır; nihai kabul incelemesinde ayrıca bakılır. Bu paket o satırları silmez.

## Sonuç kodları

- `INDEPENDENT_RETEST_PASS`: 1–13 geçti ve koşu bağımsız tekrarlayıcıya aittir.
- `INDEPENDENT_RETEST_FAIL`: herhangi bir zorunlu satır kaldı.
- `INDEPENDENT_RETEST_INCOMPLETE`: root, GUI oturumu, Qwen veya kurulu servis olmadığı için satır koşulamadı. Eksik satır geçmiş sayılmaz.

`INDEPENDENT_RETEST_PASS` Faz 8 `accepted` kararı değildir.
