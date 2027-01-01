# MARATON

MARATON, kullanıcının bilgisayarında çalışan, tek karar merkezine sahip yerel bir dijital ajan projesidir.

Bu depo sıfırdan oluşturulmaktadır. Önceki projelerden kod, mimari veya veri taşınmaz.

## Amaç

Kullanıcının hedefini anlamak, plan oluşturmak, kayıtlı araçları seçmek, her araç çağrısını güvenlik politikasından geçirmek, sonucu bağımsız doğrulamak ve deneyimlerden öğrenmek.

Tek karar merkezi **MARATON Core**'dur. Model planlamaya yardım eder. Güvenlik politikasını geçersiz kılamaz. Harici ajanlar, ileride kullanılırsa, yalnızca kendilerine verilen sınırlı işi yapar.

## Bu fazın durumu

Güncel geliştirme fazı **Faz 11 Browser Intelligence**'dır. Faz 8 `accepted` veya `live_verified` değildir. Faz 12 GUI henüz başlatılmadı.

Canlı test çalıştırılması fazın `live_verified` kapanışı değildir. Kod, test ve canlı doğrulama ayrı durumlardır. Mock testlerin geçmesi `live_verified` anlamına gelmez.

- Faz 6: Yerel Qwen3.5-9B ModelClient gerçek llama.cpp sunucusuna bağlandı; canlı bağlantı, streaming ve tool-call senaryoları denendi. `live_verified` kapanışı henüz yapılmadı.
- Faz 7: Gerçek Qwen ile Agent Loop A–H senaryoları çalıştırıldı. Model kararları, tool-call geçmişi, tool-result geri dönüşü, hata sonrası alternatif deneme ve memory erişimi test edildi. `live_verified` kapanışı henüz yapılmadı.
- Faz 8: Kod ve testler vardır. Bu GNOME/Wayland makinede File hash, Qwen + Command, Qwen + Browser, salt okunur GUI crate canlı senaryoları ve Qwen CLI `--verify-window` koşuları kaydedildi. GUI kontrolü yoktur. Varsayılan test koşusu canlı GUI testini `ignored` / `SKIPPED` bırakır; canlı doğrulama ayrı komuttur. Kod ve kapanış kriterleri donduruldu; bağımsız tekrar paketi `docs/phase8-freeze/` altındadır. Faz `accepted` veya `live_verified` değildir.
- Faz 9: Gerçek Qwen ile araç yürütme ve sonuçların modele dönmesi canlı senaryolarda denendi. Faz `live_verified` kapanışı yapılmadı.
- Faz 10: Canlı testte proje dosya araçları kullanıldı. Bu, bütün terminal/host komutlarının canlı doğrulandığını kanıtlamaz. Faz `live_verified` kapanışı yapılmadı.
- Faz 11: Gerçek Firefox + gerçek yerel Qwen ile canlı browser döngüsü çalıştırıldı. İlk deneme plan tekrarı nedeniyle başarısız oldu; ikinci deneme başarılı oldu. Canlı G senaryosu test harness içinde `allow_browser_loopback_for_tests()` kullandı. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor. Test sunucusunun test sonunda SIGTERM ile kapatılması normal temizliktir.
- Faz 12: Henüz başlatılmadı.

Üretim görev yürütmesi Rust Core CLI üzerindedir. `python -m maraton` karar vermez, derlenmiş Rust `maraton` CLI'yi başlatır. Python kodu silinmedi; bütün sistem tamamen Rust'a taşınmış değildir.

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
| Üretim görev yürütmesi | Rust Core CLI; Python karar vermez |
| Python paketi | referans katman duruyor; silinmedi |
| Gerçek araç yürütme | Rust kod/test uygulandı; canlı Qwen senaryolarında denendi; `live_verified` değil |
| Çalışan karar döngüsü | implemented, tested; canlı Qwen A–H senaryoları çalıştı |
| Canlı Qwen Agent Loop doğrulaması | canlı senaryolar çalıştı; faz `live_verified` kapanışı yapılmadı |
| Canlı Qwen ModelClient doğrulaması | yerel llama.cpp bağlantısı, streaming ve tool-call denendi; `live_verified` değil |
| Gerçek model sunucusu bağlantısı | yerel llama.cpp üzerinde canlı bağlandı; fallback yok; `live_verified` kapanışı yok |
| Bağımsız doğrulama motoru | Faz 8 Implemented, tested; canlı senaryolar bu makinede çalıştı; Accepted değil |
| Python Verification istemcisi | Rust motora bağlı `in_progress`; Python `Verified` üretemez; Faz 8 kapanışı yok |
| Tool Executor | implemented, tested; canlı Qwen araç dönüşü denendi; `live_verified` değil |
| Terminal Execution Engine | kod/test uygulandı; bütün terminal/host komutları canlı doğrulanmadı |
| Proje dosya araçları | kod/test uygulandı; canlı Qwen senaryolarında kullanıldı; yazma varsayılan kapalı; silme kapalı |
| Süreç gözlemi ve uygulama keşfi | kod/test uygulandı; kill/servis/GUI açma yok |
| Browser Intelligence | kod/test uygulandı; Firefox izole profil; gerçek Firefox + Qwen canlı denendi; üretim `localhost_blocked` duruyor; `live_verified` değil |
| File Evidence Collector | geliştirme kapsamında; canlı hash testi `Verified` üretebildi; Faz 8 kapanışı yok |
| Process/Command Evidence Collector | gerçek terminal.run yürütmesinden kanıt üretir; Faz 8 kapanışı yok |
| Browser Evidence Collector | gerçek Firefox sayfa gözleminden kanıt üretir; Faz 8 kapanışı yok |
| GUI Evidence Collector | salt okunur gözlem; mouse/klavye yok; ayrı UID daemon ve oturum UID portal broker; üretimde collector/broker yoksa fail-closed; Faz 8 kapanışı yok |
| Kanıt provenance sınırı | collector_id string'i güven sayılmaz; Faz 8 kapanışı yok |
| Canlı browser doğrulaması | gerçek gözlem + BrowserSnapshot kuralı çalışır; Faz 8 kapanışı yok |
| Canlı GUI doğrulaması | GNOME/Wayland gözlemi denendi; XFCE/X11 nested denemede Screenshot portalı yoktu ve fail-closed kaldı; KDE/wlroots denenmedi; Faz 8 `live_verified` kapanışı yok |
| Canlı komut doğrulaması | gerçek yürütme kanıtı ile CommandOutput kuralı çalışır; Faz 8 kapanışı yok |
| Yerel API sunucusu | not_implemented |
| Host kontrolü | not_implemented |
| Harici ajanlar | not_implemented |

Gateway `prepare_call` karar üretir. Yürütme yalnızca Core → Gateway `invoke_call` → Policy → Executor zincirindedir. Model doğrudan executor çağıramaz. Handler öncesinde SQLite idempotency rezervasyonu alınır. Tool sonucu `verified_success` üretmez. Terminal komutları executable + argv olarak çalışır; serbest metin shell'e verilmez. Browser araçları Firefox/geckodriver ile izole profilde çalışır. GUI bu fazda yoktur. Ayrıntı: [docs/TERMINAL_OS.md](docs/TERMINAL_OS.md), [docs/BROWSER_INTELLIGENCE.md](docs/BROWSER_INTELLIGENCE.md).

Rust `maraton-model` yerel llama.cpp üzerindeki tek ana model `Qwen3.5-9B` `Q4_K_M` için istemciyi içerir. Model adı ve uç nokta `config/models.toml` dosyasından okunur. Fallback ve bulut bağlantısı kapalıdır. API anahtarı `MARATON_MODEL_API_KEY` ortam değişkeninden alınır.

Faz 7 Agent Loop gerçek Qwen A–H senaryolarında çalıştı; faz `live_verified` kapanışı yapılmadı. Faz 8 sürmektedir. Faz 9 canlı Qwen araç yürütmesi denendi; `live_verified` değildir. Faz 10 canlı testte proje dosya araçları kullanıldı; bütün terminal/host komutları canlı doğrulanmış sayılmaz. Faz 11 gerçek Firefox + Qwen döngüsü denendi; üretim localhost politikası gevşetilmedi. Faz 12 henüz başlatılmadı. Mock testlerin geçmesi `live_verified` faz kapanışı anlamına gelmez. `completion_claim` ile `verified_success` aynı şey değildir. Modelin tamamlandı demesi `verified_success` üretmez. Kanıt olmadan `Verified` üretilemez. Tool sonucu bağımsız verification yerine geçmez. Gerçek araç sonucu bağımsız verification değildir.

Bellek motoru SQLite ve FTS5 kullanır. Rutin hafıza işlemleri onay istemez.

## Varsayılan güvenlik duruşu

- API adresi: `127.0.0.1:8741` (sunucu henüz yok)
- Model uç noktası: `http://127.0.0.1:8080/v1` (Qwen3.5-9B; Core sunucuyu kendisi başlatmaz; canlı bağlantı denendi; `live_verified` kapanışı yok). CLI testleri bu üretim uç noktasını değiştirmez; geçici port için `MARATON_MODELS_CONFIG` kullanır.
- Yedek model: yok
- Host kontrolü: kapalı
- Harici ajanlar: kapalı
- Sistem değişikliği, dış etki ve yıkıcı işlemler: onay gerekir
- Bilinmeyen araçlar: reddedilir

Localhost tek başına güvenlik sınırı kabul edilmez.

## Dizinler

- `config/` yapılandırma
- `docs/` mimari sözleşme
- `src/maraton/` Python paketi (referans katman; karar vermez)
- `rust/` Rust workspace (üretim görev yürütmesi Core CLI)
- `data/` bellek, görev, denetim, kanıt ve beceri verisi
- `var/` günlük ve tarayıcı profili
- `tests/` birim, bütünleşme ve güvenlik testleri

## Çalıştırma

Yerel `llama-server` çalışıyorsa görev şöyle başlatılır:

```bash
cd rust && cargo build -p maraton-core --bin maraton
PYTHONPATH=src python3 -m maraton --goal "2+2 kaç eder?"
```

Python karar vermez. Model sunucusu kapalıysa `ModelUnavailable` döner. Cloud veya başka model fallback'i yoktur.

Testler:

```bash
python3 -m pytest tests/unit tests/security
cd rust && cargo test --workspace
```

Birim ve bütünleşme testleri GUI oturumu gerektirmez. Canlı GUI collector testi varsayılan `cargo test` içinde `ignored` / `SKIPPED` olarak kalır ve başarılı canlı test sayılmaz. GNOME/Wayland canlı doğrulaması ayrı komutla çalışır:

```bash
MARATON_GUI_LIVE=1 MARATON_GUI_COLLECTOR_SOCKET=/run/maraton-gui-collector/collector.sock MARATON_GUI_COLLECTOR_UID=$(id -u maraton-collector) cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture
```

GUI oturumu yokken bu canlı test başarılı iddia edilmez. Oturumsuz fail-closed ayrı komuttur: `env -u DISPLAY -u WAYLAND_DISPLAY MARATON_GUI_NO_SESSION=1 cargo test -p maraton-verification --test gui_no_session --offline -- --ignored --nocapture`. Üretim `collect_gui` yolu `config/maraton.toml` `[gui]` değerlerini kullanır; collector veya portal broker yoksa fail-closed reddeder ve yerel helper'a sessizce düşmez. Ortam değişkenleri belgelenmiş override'dır. Capture helper'a açık descriptor veya mühürlü anonim `memfd` ile verilir; helper observation dizinine path ile yazmaz ve portal kaynağını silmez. Kalıcı screenshot ayrı UID `maraton-gui-collector` deposundadır; host UID bu dizini doğrudan okuyamaz. Canlı testler yerel helper yolunu, test sürecinin başlattığı portal broker + `memfd` yolunu ve kurulu `systemd --user` broker servisini ayrı raporlar. Kurulum: `./deploy/install-gui-portal-broker.sh`. Önceden var olan dizin veya dosya silinmez. Restart sonrası yarım observation'lar tespit edilir. Faz 8 `accepted` veya `live_verified` değildir. Faz 12 başlatılmadı.

## Belgeler

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/AGENT_LOOP.md](docs/AGENT_LOOP.md)
- [docs/SECURITY.md](docs/SECURITY.md)
- [docs/MEMORY_DESIGN.md](docs/MEMORY_DESIGN.md)
- [docs/TOOL_SYSTEM.md](docs/TOOL_SYSTEM.md)
- [docs/VERIFICATION.md](docs/VERIFICATION.md)
- [docs/TERMINAL_OS.md](docs/TERMINAL_OS.md)
- [docs/BROWSER_INTELLIGENCE.md](docs/BROWSER_INTELLIGENCE.md)
- [docs/INVENTORY.md](docs/INVENTORY.md)
- [docs/MODEL_CLIENT.md](docs/MODEL_CLIENT.md)
