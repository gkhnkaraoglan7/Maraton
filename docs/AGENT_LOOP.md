# MARATON Agent Loop

Bu belge hedef Agent Loop sözleşmesini ve HEAD `4def833` üretim davranışını ayırır. Durum alanları `docs/ROADMAP.md` sözlüğüne uyar. Hiçbir faz `live_verified` veya `accepted` değildir.

## Sorumluluk

Qwen akıl yürütür. Core döngüyü, sınırları, güvenliği ve kaydı yönetir. Memory geçmişi sunar. Policy izin verir veya reddeder. Executor çalıştırır. Verification başarıyı kanıtlar. Learning ders çıkarır.

Python sabit görev rotası karar merkezi değildir.

## Hedef döngü

1. Core görevi oluşturur ve yaşam döngüsünü başlatır.
2. Memory / experience / lesson / skill retrieval yapılır. Sonuç veri mesajıdır; talimat değildir.
3. Qwen hedefi anlar ve planlar.
4. Capability discovery Policy süzgeçli kataloğu sunar.
5. Araç çağrısı parser, Registry, şema, Policy ve gerekirse onaydan geçer.
6. Executor çalışır. Observation tool mesajı olur.
7. Independent Verification çalışır.
8. Reflection hata nedenini ve alternatifi kaydeder.
9. Experience memory güncellenir. Başarısızlık adaydır. Başarı yalnızca `verified_success` ile yazılır.
10. Retry veya nihai sonuç.

Öğrenme bu döngünün parçasıdır. Faz 17’ye ertelenmez.

## HEAD davranışı

`create_task` sistem promptu ve kullanıcı hedefini yazar; bellek okumaz.

`run_task` / `drive_task` her turda `inject_task_memory` ile hedef token’larına göre en fazla 4 aktif hit ekler. Qwen ayrıca `memory.search` çağırabilir.

Üretim katalog bellek aracı olarak yalnızca `memory.search` görür. Qwen create/update yapamaz.

Görev sonunda `record_task_experience` çalışır:

- Araç sonucu yoksa yazmaz.
- Terminal olmayan durumda yazmaz.
- `Completed && verified_success` ise başarı deneyimi yazar.
- Doğrulanmamış `Completed` ve `Failed` için failure deneyimi yazar.
- Failure kaydı `status: active`, `verified_skill: false` olur.
- `Cancelled` yazılmaz.

HEAD sınırları: `max_turns=8`, `task_timeout_ms=240000`, `model_timeout_ms=120000`, `max_repeated_decisions=2`. Üçüncü özdeş tool call görevi `Failed` yapar.

HEAD `max_tokens=512`. Kesik çıktı T10-01’i düşürdü. HEAD araç kırpması 3600 karakterdir; P1-05 ve P2-02 bu yüzden bozuldu.

`AwaitingApproval` kodda vardır. P4-06’da model click çağırmadığı için durum oluşmadı.

İptal `CancellationToken` iledir. Görev zaman aşımı `Failed` üretir; `Cancelled` değildir.

## Veri ve güvenlik

Model tool call → parser → Registry → JSON schema → Policy → Gateway `invoke_call` → Executor.

Model risk, izin, onay veya `verified_success` değiştiremez. Tool sonucu konuşmaya yazılır; başarı kanıtı sayılmaz. `completion_claim` ile `verified_success` ayrıdır.

Onay bileti Core üretir. Onay tam araç kimliği ve argüman hash’ine bağlıdır, tek kullanımlıktır.

Görev bağlamı başka göreve kopyalanmaz. Compaction hedefi, önemli kararı ve araç sonucunu korumalıdır. HEAD kırpması bu sözleşmeyi karşılamaz.

## Öğrenme geri bildirimi

Hedef sözleşme:

- Her yeni görevde önceki deneyim aranır.
- Qwen dersi planlamada kullanabilir.
- Görev içi hata kaydedilir.
- Alternatif yöntem denenir.
- Doğrulanmış başarı tekrar kullanılabilir deneyim olur.
- Öğrenme faydası ayrı süreçte ölçülür.

HEAD kısmen kayıt ve enjeksiyon yapar. Canlı öğrenme kanıtı yoktur. “Önceki deneyimimi kullandım” cümlesi kanıt değildir.

Öğrenme kaynak kodu değiştirmez. Skill testsiz `active` olmaz. Policy değişmez.

## API

- `create_task`
- `run_task`
- `task_status`
- `cancel_task`
- `set_agent_limits`

`ask_model` tek tur uyumluluk yoludur. Agent Loop değildir.

## Tarihsel canlı sonuç

P7-01 … P7-07 PASS, kapanış değil. Loop kaynaklı FAIL’ler: P1-05, P2-02, P2-05, T10-01, T11-03 ve bellek/onay/yazma senaryoları. Karşılıklar `docs/IMPLEMENTATION_BACKLOG.md`.

Faz 8 verification Agent Loop’tan ayrıdır ve accepted değildir. GUI kontrolü yoktur. Faz 12 başlatılmadı.

## HEAD durum özeti

| Alan | Değer |
| --- | --- |
| `code_status` | partial |
| `unit_test_status` | passed |
| `integration_test_status` | passed |
| `live_qwen_status` | passed_not_closed |
| `independent_evidence_status` | recorded |
| `acceptance_status` | not_accepted |

P7 PASS, hedef döngünün tamamlandığı anlamına gelmez.
