# MARATON

MARATON, kullanıcının bilgisayarında çalışan, tek karar merkezine sahip yerel bir dijital ajan projesidir.

Bu depo sıfırdan oluşturulmaktadır. Önceki projelerden kod, mimari veya veri taşınmaz.

## Amaç

Kullanıcının hedefini anlamak, önceki deneyimleri getirmek, Qwen ile planlamak, kayıtlı araçları seçmek, her çağrıyı Policy Engine’den geçirmek, sonucu bağımsız doğrulamak ve doğrulanmış deneyimden öğrenmek.

Tek yürütme ve güvenlik merkezi **MARATON Core**’dur. Qwen3.5-9B akıl yürütür. Model Policy’yi geçersiz kılamaz.

Hedef döngü:

`User Goal → Core → Memory/Experience Retrieval → Qwen → Capability Discovery → Policy/Approval → Tool Execution → Observation → Independent Verification → Reflection → Experience Update → Retry or Final Result`

## Durum

Durum alanları `docs/ROADMAP.md` içindeki sözlüğe uyar: `code_status`, `unit_test_status`, `integration_test_status`, `live_qwen_status`, `independent_evidence_status`, `acceptance_status`.

`implemented`, `tested`, `live_verified` ve `accepted` birbirinin yerine kullanılmaz. Hiçbir faz `accepted` veya `live_verified` değildir.

Güncel yayın tabanı GitHub HEAD `4def833ffb8c1f3c399a6bd3c4c70774962a7259`dir. 1 Ocak 2027 canlı raporu 13 FAIL kaydeder: P1-01, P1-05, P2-02, P2-03, P2-05, P4-06, P5-01, P5-04, P9-07, T10-01, T10-04, T10-05, T11-03. Tarihsel rapor değiştirilmez: `docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md`.

Faz 8 kodu ve kriterleri dondurulmuştur; `accepted` değildir. Faz 12 başlatılmadı. Faz 9–11 kodu depoda vardır; Faz 8 kabulü olmadan bu fazlar kapanmış sayılmaz. Öğrenme Faz 17’yi beklemez; üretim CRUD ve Agent Loop öğrenmesi henüz hedef sözleşmede değildir.

Çalışma ağacında commit edilmemiş Agent Loop değişiklikleri olabilir. README durumu HEAD’e göredir.

| Yetenek | HEAD özeti |
| --- | --- |
| Üretim CLI | `python -m maraton` Rust CLI başlatır; Python karar vermez |
| Yerel Qwen3.5-9B | bağlantı denendi; kapanış yok |
| Agent Loop | kod/test vardır; hedef öğrenme döngüsü eksik; kapanış yok |
| Policy / Registry / Gateway | kod/test vardır; canlı onay P4-06 FAIL |
| Memory Engine | motor CRUD vardır; üretim katalog yalnızca `memory.search` |
| Verification | Faz 8 dondurulmuş; replay gerekli; accepted değil |
| Executor | kod/test vardır; canlı timeout P9-07 FAIL |
| Terminal / OS | okuma denendi; yazma/düzenleme/dizin FAIL |
| Browser | Firefox denendi; T11-03 FAIL; `localhost_blocked` durur |
| GUI kontrol | Faz 12; başlatılmadı |
| Skill / Tool Creator / Research | başlatılmadı |
| API sunucusu | yok |
| Host kontrol / harici ajan | kapalı |

`completion_claim` ile `verified_success` aynı şey değildir. Tool sonucu bağımsız verification değildir.

## Varsayılan güvenlik duruşu

- API: `127.0.0.1:8741` (sunucu yok)
- Model: `http://127.0.0.1:8080/v1` (`Qwen3.5-9B`; Core sunucuyu başlatmaz)
- Yedek model: yok
- Host kontrolü: kapalı
- Harici ajanlar: kapalı
- Bilinmeyen araç: reddedilir

## Çalıştırma

```bash
cd rust && cargo build -p maraton-core --bin maraton
PYTHONPATH=src python3 -m maraton --goal "2+2 kaç eder?"
```

```bash
python3 -m pytest tests/unit tests/security
cd rust && cargo test --workspace
```

Canlı GUI testi varsayılan `cargo test` içinde ignored kalır ve başarı sayılmaz.

## Belgeler

- [docs/ROADMAP.md](docs/ROADMAP.md)
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/AGENT_LOOP.md](docs/AGENT_LOOP.md)
- [docs/IMPLEMENTATION_BACKLOG.md](docs/IMPLEMENTATION_BACKLOG.md)
- [docs/SECURITY.md](docs/SECURITY.md)
- [docs/MEMORY_DESIGN.md](docs/MEMORY_DESIGN.md)
- [docs/TOOL_SYSTEM.md](docs/TOOL_SYSTEM.md)
- [docs/VERIFICATION.md](docs/VERIFICATION.md)
- [docs/TERMINAL_OS.md](docs/TERMINAL_OS.md)
- [docs/BROWSER_INTELLIGENCE.md](docs/BROWSER_INTELLIGENCE.md)
- [docs/INVENTORY.md](docs/INVENTORY.md)
- [docs/MODEL_CLIENT.md](docs/MODEL_CLIENT.md)
- [docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md](docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md)
- [docs/phase8-freeze/](docs/phase8-freeze/)
- [docs/adr/ADR-0001-phase8-same-machine-replay.md](docs/adr/ADR-0001-phase8-same-machine-replay.md)
