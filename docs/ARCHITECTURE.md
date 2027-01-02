# MARATON Mimarisi

Bu belge hedef mimariyi ve HEAD `4def833ffb8c1f3c399a6bd3c4c70774962a7259` üzerindeki gerçek kod durumunu birlikte tutar. Belgede yazması uygulama kanıtı değildir.

Durum sözlüğü: `code_status`, `unit_test_status`, `integration_test_status`, `live_qwen_status`, `independent_evidence_status`, `acceptance_status`. `implemented`, `tested`, `live_verified` ve `accepted` birbirinin yerine kullanılmaz. Eski `verified` kayıtları Python güvenlik katmanının önceki doğrulamasıdır; faz kabulü değildir.

Hiçbir faz `accepted` veya `live_verified` değildir. Faz 8 ürün kodu dondurulmuştur. Faz 12 başlatılmadı. Ayrıntılı faz tablosu: `docs/ROADMAP.md`. Görevler: `docs/IMPLEMENTATION_BACKLOG.md`.

Tarihsel canlı FAIL listesi: P1-01, P1-05, P2-02, P2-03, P2-05, P4-06, P5-01, P5-04, P9-07, T10-01, T10-04, T10-05, T11-03. Rapor `docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md` değiştirilmez.

## Temel ilkeler

1. **Model Intelligence, Core Execution.** Qwen3.5-9B merkezi akıl yürütme motorudur. MARATON Core görev yaşam döngüsünü, araç güvenliğini, izinleri, doğrulamayı ve kaynakları yönetir.
2. Python veya Rust, kullanıcı niyetini sabit kurallarla önceden çözüp Qwen’i devre dışı bırakmaz.
3. Öğrenme ilk günden vardır. Faz 17 ileri değerlendirmedir.
4. Hafıza ve öğrenme üretim Agent Loop içindedir. Motor API’sinin varlığı yeterli değildir.
5. Bilinmeyen görevde genel keşif yapılır. Uygulama adına özel çözücü yazılmaz.
6. Policy Engine tek güvenlik karar merkezidir. Model risk, izin, onay veya `verified_success` değiştiremez.
7. Tool sonucu bağımsız verification değildir. `completion_claim` başarı kanıtı değildir.
8. Öğrenme Policy Engine’i değiştiremez. Yeni skill ve araç doğrulanmadan etkinleşmez.
9. Öğrenilen ders hemen kaynak kodu değiştirmez.

## Hedef görev döngüsü

```text
User Goal
→ Core Task Lifecycle
→ Memory / Experience Retrieval
→ Qwen Reasoning and Planning
→ Capability Discovery
→ Policy / Approval
→ Tool Execution
→ Observation
→ Independent Verification
→ Reflection and Error Analysis
→ Experience Memory Update
→ Retry or Final Result
```

| Bileşen | Sorumluluk | Yapmadığı iş |
| --- | --- | --- |
| Kullanıcı hedefi | İşi başlatır | Güvenlik kararı vermez |
| MARATON Core | Görev kimliği, durum, tur/zaman/kaynak, döngü sırası | Kullanıcı niyetini sabit kuralla çözmez |
| Memory | Kayıt, sürüm, arama, deneyim adayı, ders sunumu | Policy kararı vermez; verified_success üretmez |
| Qwen3.5-9B | Anlama, plan, araç seçimi, sonuç değerlendirme, alternatif | Araç çalıştırmaz; risk/izin değiştirmez |
| Capability Discovery | Policy süzgeçli katalog; eksik yeteneği görünür kılar | Yürütme izni vermez |
| Policy / Approval | allow, deny, requires_approval | Model metnini komut saymaz |
| Tool Executor | İzinli handler, timeout, iptal, audit | Doğrulama başarısı üretmez |
| Observation | Gerçek sistem/tool çıktısını göreve bağlar | Başarı iddiası değildir |
| Verification | Bağımsız kanıt ve kural | Model cümlesini kanıt saymaz |
| Learning | Hata analizi, ders, deneyim güncellemesi | Kaynak kodu hemen değiştirmez; Policy değiştirmez |
| Skill / Tool Creator | Aday yetenek üretir, test ettirir | Doğrulanmadan etkinleştirmez |

## HEAD üretim yolu ile hedef arasındaki fark

Üretim girişi `PYTHONPATH=src python3 -m maraton` → Rust `maraton` CLI. Python karar vermez.

HEAD’de çalışan sıra kabaca şudur: hedef → Core → Qwen → katalog → Policy/Gateway/Executor → tool sonucu → Qwen → isteğe bağlı verification → görev sonu deneyim yazımı.

Hedefte zorunlu olup HEAD’de eksik veya kısmi olanlar:

- Üretim katalogda `memory.search` vardır; create/get/update/history araçları yoktur.
- Deneyim kaydı görev sonunda vardır; başarısızlık `active` yazılır, aday durum yoktur.
- Retrieval hedef token enjeksiyonu ve `memory.search` iledir; lesson/skill lifecycle üretim sözleşmesi değildir.
- Görev içi yansıma ve öğrenme geri bildirimi ayrı adım değildir.
- Canlı yazma, onay, timeout, görünür metin senaryoları tarihsel raporda FAIL’dir.
- Faz 14–16 araştırma/skill/tool creator yoktur.

Commit edilmemiş çalışma ağacı Agent Loop yamaları bu mimari belgenin HEAD durumunu değiştirmez.

## Tek karar merkezi

Kullanıcı girdisini MARATON Core karşılar. Planlama Qwen yardımıyla Core döngüsünde yürür. Model doğrudan araç çalıştıramaz. Her çağrı Gateway üzerinden Policy’ye gider. Yürütme yalnızca `invoke_call` iledir. `prepare_call` handler çalıştırmaz.

Harici ajanlar kapalıdır. `external_agents = "disabled"`.

## Modüller

| Modül | Rust crate | HEAD `code_status` | Not |
| --- | --- | --- | --- |
| Core / Agent Loop | `maraton-core` | partial | Döngü vardır; hedef öğrenme entegrasyonu eksiktir |
| Policy | `maraton-policy` | implemented | Canlı onay senaryosu FAIL |
| Tools / Gateway / Executor | `maraton-tools` | implemented | Canlı timeout ve yazma FAIL |
| Memory | `maraton-memory` | implemented | Motor CRUD vardır; üretim model CRUD yoktur |
| Model | `maraton-model` | implemented | Yerel Qwen; çıktı/kırpma açıkları vardır |
| Verification | `maraton-verification` | implemented | Faz 8 dondurulmuş; accepted değil |
| API | `maraton-api` | partial | Sunucu yok |
| Learn | yok | not_started | Python `learn` `not_implemented`; temel kayıt Memory/Core’dadır |
| Skill/Tool Creator | yok | not_started | Faz 14–15 |

Python paketi referans katmandır. Üretim giriş noktası Python Policy/Gateway/Memory import etmez. Bağımlılık yönü: `maraton-core` → policy, tools, memory, model, verification. Döngüsel bağımlılık yoktur.

`project_root` dosya/terminal kapsamıdır. `memory_root` SQLite bellek köküdür.

## ModelClient

Tek ana model yerel `Qwen3.5-9B` `Q4_K_M`. Uç nokta `http://127.0.0.1:8080/v1`. Cloud ve fallback yasaktır. Core llama-server başlatmaz. Kimlik `/v1/models` ile doğrulanır.

HEAD `config/models.toml`: `context_limit=10240`, `max_tokens=512`. llama-server hedefi `-c 10240 --parallel 1 -ngl 99`.

Streaming SSE kullanır. Kesik tool call tamamlanmış çağrı sayılmaz. `finish_reason=length` nihai cevap değildir.

Token sayımı: Agent Loop mümkün olduğunda llama.cpp `/apply-template` ve `/tokenize` kullanır. Aksi halde yaklaşık sayım `approximate` olarak kalır. HEAD bağlam kırpması araç sonucunu 3600 karakterden keser ve JSON’u bozabilir.

## Araç ve politika

Keşif `list_tools_for_model` ile Policy süzgecinden geçer. Observe izninde HEAD kataloğu 45 araçtır. Yazma araçları varsayılan kapalıdır. HEAD `--grant-tool` aracı açar; `project` iznini kendiliğinden eklemez. İzin yoksa araç katalogdan düşer.

Onay sınıfları: `system_change`, `host_control`, `external_effect`, `destructive`, `browser_interaction`. Observation ve `project_change` rutin onay istemez. `AwaitingApproval` yalnızca model onaylı aracı çağırırsa oluşur.

Ayrıntı: `docs/TOOL_SYSTEM.md`, `docs/SECURITY.md`.

## Bellek ve öğrenme

Motor yedi kategoriyi SQLite/FTS5 ile tutar. Rutin bellek işlemi yüksek risk onayı istemez.

HEAD üretim Agent Loop:

- `memory.search` kayıtlıdır.
- `run_task` her turda hedefe göre en fazla 4 aktif hit enjekte eder.
- Terminal görev sonunda, araç çalışmışsa deneyim yazar.
- Başarı kaydı `verified_success` ister.
- Başarısızlık `experience` + `active` + `verified_skill=false` olur.

Hedef: Qwen CRUD kullanır; başarısızlık aday deneyimdir; her yeni görev ders/skill/experience getirir; öğrenme ayrı süreçte ölçülür.

Faz 5 üretim CRUD ve temel deneyim kaydıdır. Faz 13 gelişmiş konsolidasyon ve taşınabilirliktir. Faz 7 temel öğrenme döngüsüdür. Faz 17 fayda ölçümü ve sürekli iyileştirmedir.

Ayrıntı: `docs/MEMORY_DESIGN.md`, `docs/AGENT_LOOP.md`.

## Doğrulama

Verification Engine File, Command, Browser ve salt okunur GUI gözlemi toplar. GUI kontrolü Faz 12’dir. `verified_success` yalnızca `Verified` ile true olur. CLI çıkış `0` yalnızca `Completed` ve `verified_success` içindir.

Faz 8 dondurma SHA `085cd38`. Tarihsel paket `docs/phase8-freeze/` değişmez. Aynı-makine replay önerisi `docs/adr/ADR-0001-phase8-same-machine-replay.md` içindedir; dondurulmuş satır 14’ü sessizce değiştirmez.

Verification sonucu öğrenme kaydına bağlanmalıdır. Tool `Succeeded` verification değildir.

## Veri akışı

1. Core görevi oluşturur.
2. Memory/experience retrieval veri mesajı ekler.
3. Qwen planlar veya araç seçer.
4. Katalog Policy ile süzülür.
5. Gateway şema ve Policy uygular.
6. Gerekirse onay alınır.
7. Executor timeout ve iptal ile çalışır.
8. Observation tool mesajı olur.
9. Independent Verification çalışır.
10. Learning deneyimi günceller.
11. Retry veya nihai sonuç.

HEAD bu sıranın 3–8 ve kısmi 9–10 parçalarını taşır. 2, 10 ve üretim bellek yazması hedefin gerisindedir.

## CLI çıkış kodları

`0` yalnızca `Completed` ve `verified_success`; `1` `Failed`; `2` tamamlandı ama doğrulanmadı veya model yok; `3` `NeedsUserInput`; `4` `AwaitingApproval`; `5` verification `Error`; `64` CLI kullanım hatası; `130` `Cancelled`.

## Faz 5 / 13 ve Faz 7 / 17 ayrımı

| Konu | Erken faz | İleri faz |
| --- | --- | --- |
| Bellek CRUD ve model erişimi | Faz 5 | — |
| Temel deneyim kaydı ve retrieval | Faz 5 + Faz 7 | — |
| Konsolidasyon, taşıma, ileri çelişki | — | Faz 13 |
| Görev içi öğrenme geri bildirimi | Faz 7 | — |
| Öğrenme faydasının ölçümü | — | Faz 17 |
| Kaynak kod değişikliği | yasak | Faz 19 sandbox |

## Açık mimari kararlar

- Faz 8 satır 14 ile ADR-0001 arasındaki kabul.
- Üretim `max_tokens` ve `max_turns` değerlerinin canlı ölçümle seçilmesi.
- Başarısız deneyim için ayrı aday durumunun şema tasarımı.
- Python referans katmanın ne zaman emekli edileceği.
- 45 araçlık kataloğun 10240 context içindeki kalıcı bütçesi.
- CLI onay bileti ile gerçek kullanıcı onay arayüzü.
- HEAD sonrası commit edilmemiş Agent Loop yamalarının alınıp alınmayacağı.
