# MARATON

MARATON, kullanıcının bilgisayarında çalışan, tek karar merkezine sahip yerel bir dijital ajan projesidir.

Bu depo sıfırdan oluşturulmaktadır. Önceki projelerden kod, mimari veya veri taşınmaz.

## Amaç

Kullanıcının hedefini anlamak, plan oluşturmak, kayıtlı araçları seçmek, her araç çağrısını güvenlik politikasından geçirmek, sonucu bağımsız doğrulamak ve deneyimlerden öğrenmek.

Tek karar merkezi **MARATON Core**'dur. Model planlamaya yardım eder. Güvenlik politikasını geçersiz kılamaz. Harici ajanlar, ileride kullanılırsa, yalnızca kendilerine verilen sınırlı işi yapar.

## Bu fazın durumu

Güncel geliştirme fazı **Faz 11 Browser Intelligence**'dır. Faz 9 kod/test kabulü tamamlandı; canlı Qwen doğrulaması yapılmamıştır. Faz 10 ve Faz 11 kod/test uygulandı; canlı doğrulama yapılmamıştır. Faz 8 geliştirme aşamasındadır; tamamlanmış sayılmaz. Faz 12 GUI başlatılmadı.

Faz 7 Agent Loop için kod ve testler tamamlandı. Canlı Qwen Agent Loop doğrulaması hâlâ bekliyor. Faz 6 ModelClient kodu tamamlandı; canlı Qwen doğrulaması hâlâ bekliyor. Faz 5 bellek motoru ve önceki güvenlik katmanları durur.

Kodun yazılması, testlerin geçmesi ve canlı sistemde doğrulanması ayrı durumlardır. Mock testlerin geçmesi `live_verified` anlamına gelmez.

Varsayılan çalışma zamanı hâlâ Python'dur. Rust workspace `rust/` altındadır. Python kodu silinmedi.

| Özellik | Durum |
| --- | --- |
| Dizin ve paket iskeleti | implemented |
| Yapılandırma dosyaları | implemented |
| Mimari dokümanlar | implemented |
| Policy Engine | verified |
| Tool Registry | verified |
| Schema Validator | verified |
| Onay doğrulama | verified |
| Tool Gateway karar kapısı | verified |
| Model araç keşfi | verified |
| Kalıcı bellek motoru | verified |
| Rust Policy Engine | implemented |
| Rust Tool Registry ve Gateway | implemented |
| Rust Memory Engine | implemented |
| Rust ModelClient | implemented |
| Yerel llama.cpp / Qwen3.5-9B istemcisi | implemented |
| Qwen XML tool call ayrıştırma | implemented |
| Model kimliği doğrulaması | implemented |
| Model streaming | implemented |
| Model tool call doğrulama | implemented |
| Konuşma bağlamı yönetimi | implemented |
| Rust varsayılan runtime | not_implemented |
| Gerçek araç yürütme | Rust kod/test uygulandı; canlı Qwen doğrulaması bekliyor |
| Çalışan karar döngüsü | implemented, tested; canlı Qwen doğrulaması bekliyor |
| Canlı Qwen Agent Loop doğrulaması | not_implemented |
| Canlı Qwen ModelClient doğrulaması | not_implemented |
| Gerçek model sunucusu bağlantısı | not_implemented |
| Bağımsız doğrulama motoru | Faz 8 geliştirme aşamasında; faz tamamlanmış değil |
| Tool Executor | implemented, tested |
| Terminal Execution Engine | kod/test uygulandı; canlı doğrulama bekliyor |
| Proje dosya araçları | kod/test uygulandı; yazma varsayılan kapalı; silme kapalı |
| Süreç gözlemi ve uygulama keşfi | kod/test uygulandı; kill/servis/GUI açma yok |
| Browser Intelligence | kod/test uygulandı; Firefox izole profil; canlı Qwen yok |
| File Evidence Collector | geliştirme kapsamında; canlı faz kapanışı yok |
| Process/Browser/GUI Evidence arayüzleri | arayüz hazır; canlı collector not_implemented |
| Kanıt provenance sınırı | collector_id string'i güven sayılmaz; Faz 8 kapanışı yok |
| Canlı browser/GUI/komut doğrulaması | not_implemented; CommandOutput kuralı NotImplemented |
| Yerel API sunucusu | not_implemented |
| Host kontrolü | not_implemented |
| Harici ajanlar | not_implemented |

Gateway `prepare_call` karar üretir. Yürütme yalnızca Core → Gateway `invoke_call` → Policy → Executor zincirindedir. Model doğrudan executor çağıramaz. Handler öncesinde SQLite idempotency rezervasyonu alınır. Tool sonucu `verified_success` üretmez. Terminal komutları executable + argv olarak çalışır; serbest metin shell'e verilmez. Browser araçları Firefox/geckodriver ile izole profilde çalışır. GUI bu fazda yoktur. Ayrıntı: [docs/TERMINAL_OS.md](docs/TERMINAL_OS.md), [docs/BROWSER_INTELLIGENCE.md](docs/BROWSER_INTELLIGENCE.md).

Rust `maraton-model` yerel llama.cpp üzerindeki tek ana model `Qwen3.5-9B` `Q4_K_M` için istemciyi içerir. Model adı ve uç nokta `config/models.toml` dosyasından okunur. Fallback ve bulut bağlantısı kapalıdır. API anahtarı `MARATON_MODEL_API_KEY` ortam değişkeninden alınır.

Faz 7 Agent Loop mock/scripted testlerle doğrulanmıştır; canlı Qwen3.5-9B Agent Loop doğrulaması yapılmamıştır. Faz 8 sürmektedir. Faz 9 kod/test kabulü tamamlandı. Faz 10 yapılandırılmış terminal ve OS araçları kod/test edildi; canlı Qwen veya host `live_verified` değildir. Faz 11 Firefox araçları kod/test edildi; canlı Qwen `live_verified` değildir. Faz 12 tamamlanmış değildir. Mock testlerin geçmesi gerçek Qwen3.5-9B bağlantısı, `live_verified` Agent Loop, tamamlanmış Faz 8, `live_verified` Faz 9/10/11 veya canlı araç çağırma başarısı anlamına gelmez. `completion_claim` ile `verified_success` aynı şey değildir. Modelin tamamlandı demesi `verified_success` üretmez. Kanıt olmadan `Verified` üretilemez. Tool sonucu bağımsız verification yerine geçmez.

Bellek motoru SQLite ve FTS5 kullanır. Rutin hafıza işlemleri onay istemez.

## Varsayılan güvenlik duruşu

- API adresi: `127.0.0.1:8741` (sunucu henüz yok)
- Model uç noktası: `http://127.0.0.1:8080/v1` (Qwen3.5-9B; sunucu bu fazda başlatılmaz; gerçek bağlantı test edilmedi)
- Yedek model: yok
- Host kontrolü: kapalı
- Harici ajanlar: kapalı
- Sistem değişikliği, dış etki ve yıkıcı işlemler: onay gerekir
- Bilinmeyen araçlar: reddedilir

Localhost tek başına güvenlik sınırı kabul edilmez.

## Dizinler

- `config/` yapılandırma
- `docs/` mimari sözleşme
- `src/maraton/` Python paketi (referans çalışma zamanı)
- `rust/` Rust workspace (geçiş uygulaması)
- `data/` bellek, görev, denetim, kanıt ve beceri verisi
- `var/` günlük ve tarayıcı profili
- `tests/` birim, bütünleşme ve güvenlik testleri

## Çalıştırma

Bu fazda çalıştırılacak bir ajan yoktur. `python -m maraton` bir sunucu, model veya araç başlatmaz. Model sunucusunu siz başlatmadıkça istemci canlı modele bağlanmaz.

Testler:

```bash
python3 -m pytest tests/unit tests/security
cd rust && cargo test --workspace
```

## Belgeler

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/AGENT_LOOP.md](docs/AGENT_LOOP.md)
- [docs/SECURITY.md](docs/SECURITY.md)
- [docs/MEMORY_DESIGN.md](docs/MEMORY_DESIGN.md)
- [docs/TOOL_SYSTEM.md](docs/TOOL_SYSTEM.md)
- [docs/VERIFICATION.md](docs/VERIFICATION.md)
- [docs/TERMINAL_OS.md](docs/TERMINAL_OS.md)
- [docs/BROWSER_INTELLIGENCE.md](docs/BROWSER_INTELLIGENCE.md)
