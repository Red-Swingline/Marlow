// Sets the Switch up for the Rust side: picture, buttons, sound, network.
#include <SDL2/SDL.h>
#include <arpa/inet.h>
#include <curl/curl.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <switch.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <time.h>
#include <unistd.h>

#define VERSION "0.1.0, test 17"
#define BOOKS "sdmc:/audiobooks"

typedef struct Marlow Marlow;
typedef struct {
    u32 held, touching;
    float x, y, battery;
    u32 charging;
    u8 ip[4];
    s32 clock, headset; // minutes after midnight; 0 off, 1 on; below 0 is unknown
    u32 phones;
} Input;
typedef struct { u32 texture, x, y, w, h; const u8 *rgba; } Patch;
typedef struct { u32 texture, first, count; } Batch;
typedef struct {
    const SDL_Vertex *vertices;
    u32 vertex_count;
    const int *indices;
    const Batch *batches;
    u32 batch_count;
    const Patch *patches;
    u32 patch_count, dark, quit, calm, busy;
    const char *ask_title, *ask_words;
    const char *book;
    u32 at, playing;
} View;
_Static_assert(sizeof(SDL_Vertex) == 20, "vertex layout must match Rust's");

extern Marlow *marlow_new(void);
extern u32 marlow_dry(Marlow *, u32 *);
extern void marlow_font(Marlow *, const u8 *, size_t);
extern void marlow_frame(Marlow *, const Input *, View *);
extern void marlow_typed(Marlow *, const char *);
extern void marlow_wake(Marlow *);
extern void marlow_headset(Marlow *, const u64 (*)[2], size_t);
extern void marlow_sound(Marlow *, s16 *, size_t);
extern void marlow_work(Marlow *, u32);
extern void marlow_stop(Marlow *);
extern void marlow_close(Marlow *);

static Marlow *app;
static atomic_bool quit;

// ---- small jobs for Rust, where C has the constants and structs

int hw_open(const char *path, int how) {
    static const int flags[] = {O_RDONLY, O_WRONLY | O_CREAT | O_APPEND, O_WRONLY | O_CREAT | O_TRUNC};
    return open(path, flags[how], 0666);
}
s64 hw_size(const char *path) {
    struct stat s;
    return stat(path, &s) == 0 ? (s64)s.st_size : -1;
}
int hw_folder(const char *path, int make) {
    struct stat s;
    if (make) mkdir(path, 0777);
    return stat(path, &s) == 0 && S_ISDIR(s.st_mode);
}
u64 hw_free(void) {
    struct statvfs v;
    return statvfs("sdmc:/", &v) == 0 ? (u64)v.f_bsize * v.f_bavail : 0;
}
void hw_list(const char *path, void (*each)(void *, const char *, bool), void *to) {
    DIR *d = opendir(path);
    if (!d) return;
    for (struct dirent *e; (e = readdir(d));) each(to, e->d_name, e->d_type == DT_DIR);
    closedir(d);
}
u64 hw_micros(void) { return armTicksToNs(armGetSystemTick()) / 1000; }
u64 hw_random(void) { return randomGet64(); }
void hw_nap(void) { svcSleepThread(200000); } // lets any other thread run
void hw_rest(int ms) { svcSleepThread(ms * 1000000ll); }

int hw_listen(void) {
    int s = socket(AF_INET, SOCK_STREAM, 0), on = 1;
    if (s < 0) return -1;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    struct sockaddr_in a = {.sin_family = AF_INET, .sin_port = htons(8080), .sin_addr.s_addr = htonl(INADDR_ANY)};
    if (bind(s, (struct sockaddr *)&a, sizeof a) == 0 && listen(s, 8) == 0) return s;
    close(s);
    return -1;
}
int hw_accept(int s) {
    int c = accept(s, NULL, NULL);
    struct timeval t = {.tv_sec = 8};
    if (c >= 0) {
        setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
        setsockopt(c, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
    }
    return c;
}
u32 hw_ready(const int *fds, int n, int ms) {
    struct pollfd p[16];
    if (n > 16) n = 16;
    for (int i = 0; i < n; i++) p[i] = (struct pollfd){.fd = fds[i], .events = POLLIN};
    int got = poll(p, n, ms);
    if (got < 0) hw_rest(ms);
    u32 r = 0;
    for (int i = 0; got > 0 && i < n; i++)
        if (p[i].revents) r |= 1u << i;
    return r;
}

typedef struct { u8 *to; size_t n, max; } Page;
static size_t page_part(char *b, size_t one, size_t n, void *arg) {
    Page *p = arg;
    n *= one;
    if (n > p->max - p->n) return 0; // too big: curl gives up
    memcpy(p->to + p->n, b, n);
    p->n += n;
    return n;
}
static int page_wait(void *a, curl_off_t b, curl_off_t c, curl_off_t d, curl_off_t e) {
    (void)a; (void)b; (void)c; (void)d; (void)e;
    return atomic_load(&quit); // closing the app doesn't wait for the internet
}

// What happened online, for finding faults: internet.log, started afresh each
// time Marlow opens. Only the finder thread writes it.
#define NET_LOG "sdmc:/switch/marlow/internet.log"
static void note(const char *fmt, ...) {
    static bool begun;
    static int lines;
    if (lines++ > 2000) return;
    FILE *f = fopen(NET_LOG, begun ? "a" : "w");
    if (!f) return;
    if (!begun) {
        u32 v = hosversionGet();
        fprintf(f, "Marlow " VERSION ", system %u.%u.%u, clock %lld\n", HOSVER_MAJOR(v), HOSVER_MINOR(v), HOSVER_MICRO(v), (long long)time(NULL));
    }
    begun = true;
    va_list a;
    va_start(a, fmt);
    vfprintf(f, fmt, a);
    va_end(a);
    fclose(f);
}
// curl's own remarks, but not headers or contents.
static int remark(CURL *c, curl_infotype t, char *b, size_t n, void *arg) {
    (void)c; (void)arg;
    if (t == CURLINFO_TEXT) note("  %.*s%s", (int)n, b, n && b[n - 1] == '\n' ? "" : "\n");
    return 0;
}
// After the first failure: the same connection one step at a time, with the
// system's own error for each step, which curl doesn't pass on.
static void probe(void) {
    static bool done;
    if (done) return;
    done = true;
    static const char host[] = "api.audible.com";
    u32 ip = 0;
    Result r = nifmGetCurrentIpAddress(&ip);
    note("probe: own address 0x%x %s\n", r, ip ? "yes" : "none");
    struct addrinfo want = {.ai_family = AF_INET, .ai_socktype = SOCK_STREAM}, *ai = NULL;
    int e = getaddrinfo(host, "443", &want, &ai);
    note("probe: name lookup %d %s\n", e, e ? gai_strerror(e) : "ok");
    if (e || !ai) return;
    int s = socket(AF_INET, SOCK_STREAM, 0);
    struct timeval t = {.tv_sec = 10};
    if (s >= 0) {
        setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
    }
    e = s < 0 ? -1 : connect(s, ai->ai_addr, ai->ai_addrlen);
    note("probe: connect %d errno %d system 0x%x\n", e, e ? errno : 0, e ? socketGetLastResult() : 0);
    freeaddrinfo(ai);
    if (e == 0) {
        SslContext x;
        SslConnection c;
        r = sslCreateContext(&x, SslVersion_Auto);
        note("probe: context 0x%x\n", r);
        if (R_SUCCEEDED(r)) {
            r = sslContextCreateConnection(&x, &c);
            note("probe: connection 0x%x\n", r);
            if (R_SUCCEEDED(r)) {
                note("probe: keep socket 0x%x\n", sslConnectionSetOption(&c, SslOptionType_DoNotCloseSocket, true));
                errno = 0;
                int d = socketSslConnectionSetSocketDescriptor(&c, s);
                note("probe: socket %d errno %d system 0x%x\n", d, errno, socketGetLastResult());
                note("probe: host name 0x%x\n", sslConnectionSetHostName(&c, host, strlen(host)));
                note("probe: verify 0x%x\n", sslConnectionSetVerifyOption(&c, SslVerifyOption_PeerCa | SslVerifyOption_HostName | SslVerifyOption_DateCheck));
                note("probe: timeout 0x%x\n", sslConnectionSetIoTimeout(&c, 10000));
                static u8 certs[16384];
                u32 n = 0, total = 0;
                r = sslConnectionDoHandshake(&c, &n, &total, certs, sizeof certs);
                note("probe: handshake 0x%x (%u-%u), certificate 0x%x\n", r, 2000 + R_MODULE(r), R_DESCRIPTION(r), sslConnectionGetVerifyCertError(&c));
                sslConnectionClose(&c);
                if (d >= 0 && d != s) close(d);
            }
            sslContextClose(&x);
        }
    }
    if (s >= 0) close(s);
    note("probe: end\n");
}

ssize_t hw_fetch(const char *url, u8 *buf, size_t max, char *why, size_t why_max) {
    CURL *c = curl_easy_init();
    if (!c) {
        snprintf(why, why_max, "out of memory");
        return -1;
    }
    Page p = {buf, 0, max};
    char error[CURL_ERROR_SIZE] = {0};
    note("fetch %.*s\n", (int)strcspn(url, "?"), url);
    curl_easy_setopt(c, CURLOPT_URL, url);
    curl_easy_setopt(c, CURLOPT_PROTOCOLS, (long)CURLPROTO_HTTPS);
    curl_easy_setopt(c, CURLOPT_REDIR_PROTOCOLS, (long)CURLPROTO_HTTPS);
    curl_easy_setopt(c, CURLOPT_FOLLOWLOCATION, 1L);
    curl_easy_setopt(c, CURLOPT_MAXREDIRS, 3L);
    curl_easy_setopt(c, CURLOPT_FAILONERROR, 1L);
    curl_easy_setopt(c, CURLOPT_CONNECTTIMEOUT, 10L);
    curl_easy_setopt(c, CURLOPT_TIMEOUT, 25L);
    curl_easy_setopt(c, CURLOPT_USERAGENT, "Marlow");
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, page_part);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, &p);
    curl_easy_setopt(c, CURLOPT_NOPROGRESS, 0L);
    curl_easy_setopt(c, CURLOPT_XFERINFOFUNCTION, page_wait);
    curl_easy_setopt(c, CURLOPT_ERRORBUFFER, error);
    curl_easy_setopt(c, CURLOPT_VERBOSE, 1L);
    curl_easy_setopt(c, CURLOPT_DEBUGFUNCTION, remark);
    CURLcode r = curl_easy_perform(c);
    long http = 0;
    double name = 0, link = 0, secure = 0, all = 0;
    curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &http);
    curl_easy_getinfo(c, CURLINFO_NAMELOOKUP_TIME, &name);
    curl_easy_getinfo(c, CURLINFO_CONNECT_TIME, &link);
    curl_easy_getinfo(c, CURLINFO_APPCONNECT_TIME, &secure);
    curl_easy_getinfo(c, CURLINFO_TOTAL_TIME, &all);
    curl_easy_cleanup(c);
    note("result %d %s, %s; http %ld, %u bytes; seconds: name %.2f connect %.2f secure %.2f all %.2f\n",
         r, curl_easy_strerror(r), error, http, (unsigned)p.n, name, link, secure, all);
    if (r == CURLE_OK) return (ssize_t)p.n;
    if (r == CURLE_PEER_FAILED_VERIFICATION || r == CURLE_SSL_CERTPROBLEM) {
        // Nearly always the clock: with Nintendo's servers blocked it never sets itself.
        time_t now = time(NULL);
        char day[40] = "unknown";
        struct tm *t = localtime(&now);
        if (t) strftime(day, sizeof day, "%B %d, %Y", t);
        snprintf(why, why_max, "the secure connection was refused. The Switch's date is %s; if that's wrong, set it in System Settings", day);
    } else snprintf(why, why_max, "%s (%d)", error[0] ? error : curl_easy_strerror(r), r);
    if (!atomic_load(&quit)) probe();
    return -1;
}

// ---- threads

#define BUFFERS 6
#define FRAMES 2048 // 43 ms each
static atomic_uint gaps; // times the sound ran dry while a book played
static atomic_bool playing;
static s16 sound[BUFFERS][FRAMES * 2] __attribute__((aligned(0x1000)));

static void sound_thread(void *arg) {
    (void)arg;
    static AudioOutBuffer b[BUFFERS];
    for (int i = 0; i < BUFFERS; i++) {
        b[i] = (AudioOutBuffer){.buffer = sound[i], .buffer_size = sizeof sound[i], .data_size = sizeof sound[i]};
        armDCacheFlush(sound[i], sizeof sound[i]);
        audoutAppendAudioOutBuffer(&b[i]);
    }
    while (!atomic_load(&quit)) {
        AudioOutBuffer *done = NULL;
        u32 n = 0;
        if (R_FAILED(audoutWaitPlayFinish(&done, &n, 200000000ull))) continue;
        u32 queued = 1;
        if (R_SUCCEEDED(audoutGetAudioOutBufferCount(&queued)) && queued == 0 && atomic_load(&playing)) atomic_fetch_add(&gaps, 1);
        while (done && n) {
            marlow_sound(app, done->buffer, FRAMES);
            armDCacheFlush(done->buffer, sizeof sound[0]);
            audoutAppendAudioOutBuffer(done);
            done = NULL;
            n = 0;
            if (R_FAILED(audoutGetReleasedAudioOutBuffer(&done, &n))) break;
        }
    }
}
// Buttons on Bluetooth headphones; core/src/headset.rs makes sense of them.
// The system only takes them if a setting that is off by default is on.
static bool headset_begin(s32 *setting) {
    u8 on = 0;
    u64 size = 0;
    Result r = setsysInitialize();
    if (R_SUCCEEDED(r)) {
        r = setsysGetSettingsItemValue("bluetooth_debug", "is_av_rc_tg", &on, sizeof on, &size);
        setsysExit();
    }
    if (hosversionAtLeast(13, 0, 0) && R_SUCCEEDED(r)) *setting = on != 0;
    Result q = hosversionAtLeast(12, 0, 0) ? btdrvInitialize() : 1;
    note("headphone buttons: setting %x, %d; driver %x", r, on, q);
    return R_SUCCEEDED(q);
}
// Whether Bluetooth headphones are connected.
static bool phones(void) {
    static BtmAudioDevice d[8];
    s32 n = 0;
    return R_SUCCEEDED(btmsysGetConnectedAudioDevices(d, 8, &n)) && n > 0;
}
static void headset(void) {
    static BtdrvAudioControlButtonState list[15];
    static u64 pairs[15][2];
    s32 n = 0;
    if (R_FAILED(btdrvGetAudioControlInputState(list, 15, &n)) || n < 0) return;
    if (n > 15) n = 15;
    memcpy(pairs, list, sizeof pairs);
    marlow_headset(app, pairs, n);
}
static void work_thread(void *which) { marlow_work(app, (u32)(uintptr_t)which); }

static bool begin(Thread *t, ThreadFunc f, void *arg, size_t stack, int priority, int core) {
    if (R_FAILED(threadCreate(t, f, arg, NULL, stack, priority, core))) return false;
    if (R_SUCCEEDED(threadStart(t))) return true;
    threadClose(t);
    return false;
}

// ---- the screen

static bool dark, have_lbl;
static void light(bool on) {
    if (dark != on || !have_lbl) return;
    if (on) lblSwitchBacklightOn(0);
    else lblSwitchBacklightOff(0);
    dark = !on;
}
// Never leave someone with a black HOME menu.
static void on_applet(AppletHookType what, void *arg) {
    (void)arg;
    if (dark && (what == AppletHookType_OnFocusState || what == AppletHookType_OnResume || what == AppletHookType_OnOperationMode)) {
        light(true);
        marlow_wake(app);
    }
}

static SDL_Renderer *renderer;
static SDL_Texture *textures[32];

static void load(const View *v) {
    for (u32 i = 0; i < v->patch_count; i++) {
        const Patch *p = &v->patches[i];
        if (p->texture >= 32) continue;
        SDL_Texture **t = &textures[p->texture];
        if (!*t) {
            int side = p->texture == 1 ? 2048 : (int)p->w;
            *t = SDL_CreateTexture(renderer, SDL_PIXELFORMAT_RGBA32, SDL_TEXTUREACCESS_STATIC, side, side);
            if (!*t) continue;
            void *blank = calloc(side, side * 4);
            if (blank) SDL_UpdateTexture(*t, NULL, blank, side * 4);
            free(blank);
            SDL_SetTextureBlendMode(*t, SDL_BLENDMODE_BLEND);
            SDL_SetTextureScaleMode(*t, SDL_ScaleModeLinear);
        }
        SDL_UpdateTexture(*t, &(SDL_Rect){p->x, p->y, p->w, p->h}, p->rgba, p->w * 4);
    }
}
static void draw(const View *v) {
    SDL_SetRenderDrawColor(renderer, 0, 0, 0, 255);
    SDL_RenderClear(renderer);
    SDL_SetRenderDrawBlendMode(renderer, SDL_BLENDMODE_BLEND);
    for (u32 i = 0; i < v->batch_count; i++) {
        const Batch *b = &v->batches[i];
        SDL_Texture *t = b->texture < 32 ? textures[b->texture] : NULL;
        if (b->texture && !t) continue;
        SDL_RenderGeometry(renderer, t, v->vertices, (int)v->vertex_count, v->indices + b->first, (int)b->count);
    }
    SDL_RenderPresent(renderer);
}

// TEMPORARY, for test builds: battery.log gets a line when playing starts or
// stops, when the charger or screen changes, and each minute between.
static void track(const View *v, bool psm, bool charging) {
    static bool was_playing, was_charging, was_dark, begun;
    static u64 last;
    static double from;
    static time_t since;
    bool now_playing = v->playing && v->book[0], is_dark = v->dark;
    atomic_store(&playing, now_playing);
    const char *what = NULL;
    if (now_playing != was_playing) what = now_playing ? "start" : "stop";
    else if (now_playing && charging != was_charging) what = charging ? "plugged" : "unplugged";
    else if (now_playing && is_dark != was_dark) what = is_dark ? "dark" : "light";
    else if (now_playing && hw_micros() - last > 60000000) what = "minute";
    if (!what) return;
    double left = -1;
    if (!psm || R_FAILED(psmGetRawBatteryChargePercentage(&left))) left = -1;
    time_t t = time(NULL);
    if (now_playing && (!was_playing || charging != was_charging)) { since = t; from = left; }
    was_playing = now_playing;
    was_charging = charging;
    was_dark = is_dark;
    last = hw_micros();
    FILE *f = fopen("sdmc:/switch/marlow/battery.log", "a");
    if (!f) return;
    if (!begun) fprintf(f, "# Marlow " VERSION "\n# clock\twhat\tbattery\tpower\tscreen\tminutes\tused\tgaps\tdry\tleast ms\tplace\tbook\n");
    begun = true;
    char day[32] = "?";
    struct tm *l = localtime(&t);
    if (l) strftime(day, sizeof day, "%Y-%m-%d %H:%M:%S", l);
    u32 least, dry = marlow_dry(app, &least);
    fprintf(f, "%s\t%s\t%.2f\t%s\t%s\t%.1f\t%.2f\t%u\t%u\t%d\t%u:%02u:%02u\t%s\n", day, what, left, charging ? "charger" : "battery", is_dark ? "off" : "on",
            (double)(t - since) / 60, from - left, atomic_load(&gaps), dry, (int)least, v->at / 3600, v->at / 60 % 60, v->at % 60, v->book);
    fclose(f);
}

static void ask(const View *v) {
    SwkbdConfig k;
    char words[256] = {0};
    bool ok = false;
    if (R_SUCCEEDED(swkbdCreate(&k, 0))) {
        swkbdConfigMakePresetDefault(&k);
        swkbdConfigSetHeaderText(&k, v->ask_title);
        swkbdConfigSetGuideText(&k, v->ask_title);
        swkbdConfigSetInitialText(&k, v->ask_words);
        swkbdConfigSetStringLenMax(&k, 60);
        ok = R_SUCCEEDED(swkbdShow(&k, words, sizeof words));
        swkbdClose(&k);
    }
    marlow_typed(app, ok ? words : NULL);
}

static int fail(const char *what) {
    char msg[256];
    snprintf(msg, sizeof msg, "%s: %s", what, SDL_GetError());
    SDL_Quit();
    consoleInit(NULL);
    printf("%s\n\nPress + to exit.\n", msg);
    PadState pad;
    padInitializeDefault(&pad);
    while (appletMainLoop()) {
        padUpdate(&pad);
        if (padGetButtonsDown(&pad) & HidNpadButton_Plus) break;
        consoleUpdate(NULL);
    }
    consoleExit(NULL);
    return 1;
}

static u32 buttons(u64 h) {
    static const u64 map[] = {
        HidNpadButton_A, HidNpadButton_B, HidNpadButton_X, HidNpadButton_Y, HidNpadButton_L, HidNpadButton_R, HidNpadButton_ZL, HidNpadButton_ZR,
        HidNpadButton_Plus, HidNpadButton_Minus, HidNpadButton_AnyLeft, HidNpadButton_AnyRight, HidNpadButton_AnyUp, HidNpadButton_AnyDown,
    };
    u32 r = 0;
    for (int i = 0; i < 14; i++)
        if (h & map[i]) r |= 1u << i;
    return r;
}

int main(int argc, char **argv) {
    (void)argc; (void)argv;
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    PadState pad;
    padInitializeDefault(&pad);
    hidInitializeTouchScreen();
    mkdir(BOOKS, 0777);
    mkdir("sdmc:/switch", 0777);
    mkdir("sdmc:/switch/marlow", 0777);

    if (SDL_Init(SDL_INIT_VIDEO) != 0) return fail("SDL_Init");
    SDL_Window *w = SDL_CreateWindow("Marlow", 0, 0, 1920, 1080, SDL_WINDOW_FULLSCREEN);
    if (!w) return fail("SDL_CreateWindow");
    renderer = SDL_CreateRenderer(w, -1, SDL_RENDERER_ACCELERATED | SDL_RENDERER_PRESENTVSYNC);
    if (!renderer) return fail("SDL_CreateRenderer");
    SDL_RenderSetLogicalSize(renderer, 1280, 720);

    static const SocketInitConfig net = {
        .tcp_tx_buf_size = 0x8000, .tcp_rx_buf_size = 0x40000, .tcp_tx_buf_max_size = 0x20000, .tcp_rx_buf_max_size = 0x80000,
        .udp_tx_buf_size = 0x2400, .udp_rx_buf_size = 0xA500, .sb_efficiency = 4, .num_bsd_sessions = 3, .bsd_service_type = BsdServiceType_User,
    };
    bool have_net = R_SUCCEEDED(socketInitialize(&net)), have_ip = R_SUCCEEDED(nifmInitialize(NifmServiceType_User));
    bool have_curl = have_net && curl_global_init(CURL_GLOBAL_DEFAULT) == 0;
    bool have_psm = R_SUCCEEDED(psmInitialize()), have_pl = R_SUCCEEDED(plInitialize(PlServiceType_User));
    have_lbl = R_SUCCEEDED(lblInitialize());
    bool have_sound = R_SUCCEEDED(audoutInitialize());
    if (have_sound && R_FAILED(audoutStartAudioOut())) { audoutExit(); have_sound = false; }

    app = marlow_new();
    for (int i = PlSharedFontType_Standard; have_pl && i <= PlSharedFontType_KO; i++) {
        PlFontData f;
        if (R_SUCCEEDED(plGetSharedFontByType(&f, i))) marlow_font(app, f.address, f.size);
    }
    AppletHookCookie hook;
    appletHook(&hook, on_applet, NULL);
    AppletType kind = appletGetAppletType();
    if (kind == AppletType_Application || kind == AppletType_SystemApplication)
        appletSetFocusHandlingMode(AppletFocusHandlingMode_NoSuspend); // keep playing behind the HOME menu

    static Thread t[5];
    bool run[5] = {0};
    run[0] = have_sound && begin(&t[0], sound_thread, NULL, 0x40000, 0x20, 1);
    run[1] = begin(&t[1], work_thread, (void *)0, 0x80000, 0x2D, 2);
    run[2] = have_curl && begin(&t[2], work_thread, (void *)1, 0x80000, 0x2E, 2);
    run[3] = have_net && begin(&t[3], work_thread, (void *)2, 0x80000, 0x2C, 2);
    // Beside the sound thread, which may interrupt it at any time.
    run[4] = begin(&t[4], work_thread, (void *)3, 0x80000, 0x28, 1);

    bool awake = false, have_headset, have_btm = false;
    u64 looked = 0, heard = 0;
    Input in = {.battery = -1, .clock = -1, .headset = -1};
    have_headset = headset_begin(&in.headset);
    // Only needed to know when to ask about that setting.
    if (in.headset == 0) {
        Result r = btmsysInitialize();
        have_btm = R_SUCCEEDED(r);
        note("headphones: btm:sys %x", r);
    }
    for (bool on = true; on;) {
        SDL_Event e;
        while (SDL_PollEvent(&e)) // this also runs appletMainLoop
            if (e.type == SDL_QUIT) on = false;
        bool here = appletGetFocusState() == AppletFocusState_InFocus;

        padUpdate(&pad);
        in.held = here ? buttons(padGetButtons(&pad)) : 0;
        HidTouchScreenState touch = {0};
        in.touching = here && hidGetTouchScreenStates(&touch, 1) && touch.count > 0;
        if (in.touching) { in.x = touch.touches[0].x; in.y = touch.touches[0].y; }
        u64 now = hw_micros();
        if (now - looked > 2000000) {
            looked = now;
            u32 ip = 0, percent;
            if (!have_ip || R_FAILED(nifmGetCurrentIpAddress(&ip))) ip = 0;
            memcpy(in.ip, &ip, 4);
            time_t clock = time(NULL);
            struct tm *l = localtime(&clock);
            in.clock = l ? l->tm_hour * 60 + l->tm_min : -1;
            in.phones = have_btm && phones();
            PsmChargerType c = 0;
            if (have_psm && R_SUCCEEDED(psmGetBatteryChargePercentage(&percent))) in.battery = percent;
            if (have_psm && R_SUCCEEDED(psmGetChargerType(&c))) in.charging = c != 0;
        }

        if (have_headset && now - heard > 45000) {
            heard = now;
            headset();
        }

        View v;
        marlow_frame(app, &in, &v);
        load(&v);
        if (v.quit) on = false;
        if (v.busy != awake) {
            awake = v.busy;
            appletSetMediaPlaybackState(awake); // no dimming or sleeping meanwhile
        }
        light(!v.dark);
        track(&v, have_psm, in.charging);
        if (v.ask_title) {
            ask(&v);
            continue;
        }
        if (v.dark || !here) {
            svcSleepThread(50000000ll);
            continue;
        }
        draw(&v);
        if (v.calm) svcSleepThread(16000000ll); // half the frames when little moves
    }

    light(true);
    atomic_store(&quit, true);
    marlow_stop(app);
    for (int i = 0; i < 5; i++)
        if (run[i]) { threadWaitForExit(&t[i]); threadClose(&t[i]); }
    marlow_close(app);
    if (have_sound) { audoutStopAudioOut(); audoutExit(); }
    appletSetMediaPlaybackState(false);
    appletUnhook(&hook);
    if (have_lbl) lblExit();
    if (have_pl) plExit();
    if (have_btm) btmsysExit();
    if (have_headset) btdrvExit();
    if (have_psm) psmExit();
    if (have_curl) curl_global_cleanup();
    if (have_ip) nifmExit();
    if (have_net) socketExit();
    for (int i = 0; i < 32; i++)
        if (textures[i]) SDL_DestroyTexture(textures[i]);
    SDL_DestroyRenderer(renderer);
    SDL_DestroyWindow(w);
    SDL_Quit();
    return 0;
}
