# MARATON Araç Sistemi

Durum alanları `docs/ROADMAP.md` sözlüğüne uyar. Eski `verified` sözcüğü faz kabulü değildir. Hiçbir faz `accepted` değildir.

Bütün araçlar merkezi Tool Registry üzerinden yönetilir. Policy Engine tek güvenlik karar merkezidir.

## Kayıt alanları

`tool_id`, `name`, `description`, `input_schema`, `output_schema`, `permissions`, `risk_level`, `timeout_seconds`, `enabled`, `verification_method`, `idempotency_behavior`.

`idempotency_behavior`: `idempotent`, `conditional`, `non_idempotent`.

Yeni araç varsayılan `enabled = false` kalır. Aynı `tool_id` ikinci kez kaydedilemez. Model tanımı değiştiremez.

## Seçim ve keşif

Model yalnızca Policy süzgecinden geçen araçları görür. Keşif yürütme izni değildir. Listelenmeyen araç da Gateway’de reddedilir.

Süzgeç: kayıt yok, devre dışı, geçersiz risk, eksik izin, Policy `deny`, kapalı risk sınıfı.

HEAD observe kataloğu 45 araçtır: OS gözlemi, browser araçları ve `memory.search`. Yazma, silme, kill, paket kurulumu ve upload/download varsayılan görünmez.

HEAD `--grant-tool` yalnızca `fs.write_file`, `fs.create_directory`, `fs.copy_file`, `fs.move_file` açabilir. Grant, `project` iznini kendiliğinden eklemez. İzin yoksa araç katalogdan düşer. T10-04 ve T10-05 bu yüzden FAIL’dir.

Core’un görev tavanına göre ek katalog süzmesi HEAD’de yoktur. 45 araçlık katalog 10240 context içinde ölçülmelidir.

Uygulama adına özel çözücü eklenmez. Eksik yetenek Faz 14–16’da genel creator/research ile ele alınır; doğrulanmadan etkinleşmez.

## Çağrı hattı

1. `tool_id` Registry’de aranır.
2. Etkinlik kontrol edilir.
3. Argümanlar doğrulanır.
4. Policy karar verir.
5. Gerekirse onay kontrol edilir.
6. `invoke_call` Executor’ı çalıştırır.

`prepare_call` handler çalıştırmaz. Ham `execute` kapalıdır. Gateway her çağrıda Policy’yi yeniden uygular.

## Timeout, iptal, idempotency

Executor `timeout_seconds` / `timeout_ms` uygular. Timeout `timed_out`, iptal `cancelled` üretir. Idempotency anahtarı handler öncesinde rezerve edilir.

HEAD birim testleri timeout ve iptali ayırır. Tarihsel P9-07 canlı timeout üretmedi: `find` argv düzenlemesi ve kısa süre sözdizimi hatası verdi. P9-08 iptali `model_calls=0` ile görüldü; uçuştaki araç iptali o denemede yoktu.

`terminal.run` serbest shell metni çalıştırmaz. `find` için `-maxdepth` eklenmesi komut güvenliğidir; niyet yönlendirmesi değildir. Argüman bozulursa canlı timeout senaryosu geçersiz kalır.

## Bağdaştırıcılar

Faz 10 terminal/OS ve Faz 11 browser araçları Registry + Gateway + Policy + Executor zincirindedir. Bu denetimde Faz 10/11 kodu yeniden yazılmaz. Faz 12 GUI adaptörü yoktur.

Gözlem araçları açıkça etkinleştirilir. Yazma araçları varsayılan kapalıdır. Browser click/type/select/press_key/fill_form onay ister. localhost üretimde `localhost_blocked` kalır.

Bellek: HEAD üretimde yalnızca `memory.search` kayıtlıdır. CRUD hedefi Faz 5’tir.

## Öğrenme sınırı

Tool sonucu başarı kanıtı değildir. Yeni araç Tool Creator’dan gelse bile Policy ve Verification olmadan etkinleşmez. Öğrenme sistemi registry riskini veya Policy’yi değiştiremez.

## HEAD durum özeti

| Alan | Değer |
| --- | --- |
| Registry/Gateway `code_status` | implemented |
| Executor `code_status` | implemented |
| `unit_test_status` | passed |
| `integration_test_status` | passed |
| `live_qwen_status` | failed |
| `independent_evidence_status` | recorded |
| `acceptance_status` | not_accepted |

Tarihsel FAIL: P9-07, T10-01, T10-04, T10-05, T11-03, P4-06. PASS regression listesi backlog’dadır.
