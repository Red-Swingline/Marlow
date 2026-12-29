// Sets the Switch up for the Rust side: screen, buttons, sound, network.
#include <arpa/inet.h>
#include <dirent.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <switch.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <unistd.h>

#define FOLDER "sdmc:/audiobooks"

typedef struct {
    u64 pressed;
    double battery;
    u8 ip[4];
    u32 charging, dark, gaps, applet;
} Info;
extern size_t probe_screen(const Info *info, char *out, size_t room);
extern void probe_sound(void **slot, s16 *out, size_t frames);
extern void probe_web(const atomic_bool *quit);

// ---- small jobs for Rust, where C has the constants and structs

int hw_open(const char *path, int add) {
    return add ? open(path, O_WRONLY | O_CREAT | O_APPEND, 0666) : open(path, O_RDONLY);
}
s64 hw_size(const char *path) {
    struct stat s;
    return stat(path, &s) == 0 ? (s64)s.st_size : -1;
}
u64 hw_free(void) {
    struct statvfs v;
    return statvfs("sdmc:/", &v) == 0 ? (u64)v.f_bsize * v.f_bavail : 0;
}
size_t hw_name(int i, char *out, size_t room) {
    size_t n = 0;
    DIR *d = opendir(FOLDER);
    if (!d) return 0;
    for (struct dirent *e; (e = readdir(d));)
        if (i-- == 0) {
            n = strnlen(e->d_name, room);
            memcpy(out, e->d_name, n);
            break;
        }
    closedir(d);
    return n;
}
u64 hw_micros(void) { return armTicksToNs(armGetSystemTick()) / 1000; }
u64 hw_random(void) { return randomGet64(); }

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
    if (n <= 0 || n > 16) {
        svcSleepThread(ms * 1000000ll);
        return 0;
    }
    for (int i = 0; i < n; i++) p[i] = (struct pollfd){.fd = fds[i], .events = POLLIN};
    u32 r = 0;
    int got = poll(p, n, ms);
    if (got < 0) svcSleepThread(ms * 1000000ll);
    for (int i = 0; got > 0 && i < n; i++)
        if (p[i].revents) r |= 1u << i;
    return r;
}

// ---- threads

static atomic_bool quit;
static atomic_uint gaps;

#define BUFFERS 6
#define FRAMES 4096 // 85 ms each
static s16 sound[BUFFERS][FRAMES * 2] __attribute__((aligned(0x1000)));

static void sound_thread(void *arg) {
    (void)arg;
    static AudioOutBuffer b[BUFFERS];
    static void *slot;
    for (int i = 0; i < BUFFERS; i++) {
        b[i] = (AudioOutBuffer){.buffer = sound[i], .buffer_size = sizeof sound[i], .data_size = sizeof sound[i]};
        probe_sound(&slot, sound[i], FRAMES);
        audoutAppendAudioOutBuffer(&b[i]);
    }
    while (!atomic_load(&quit)) {
        AudioOutBuffer *done = NULL;
        u32 n = 0;
        if (R_FAILED(audoutWaitPlayFinish(&done, &n, 200000000ull))) continue;
        int back = 0;
        while (done && n) {
            probe_sound(&slot, done->buffer, FRAMES);
            armDCacheFlush(done->buffer, sizeof sound[0]);
            // Everything already played: the listener heard a gap.
            bool playing = false;
            for (int i = 0; i < BUFFERS && back == 0; i++) {
                bool in = false;
                if (&b[i] != done && R_SUCCEEDED(audoutContainsAudioOutBuffer(&b[i], &in)) && in) playing = true;
            }
            if (back++ == 0 && !playing) atomic_fetch_add(&gaps, 1);
            audoutAppendAudioOutBuffer(done);
            done = NULL;
            n = 0;
            if (R_FAILED(audoutGetReleasedAudioOutBuffer(&done, &n))) break;
        }
    }
}
static void web_thread(void *arg) {
    (void)arg;
    probe_web(&quit);
}

// ---- the screen's light

static bool dark;
static void light(bool on) {
    if (on) lblSwitchBacklightOn(0);
    else lblSwitchBacklightOff(0);
    dark = !on;
}
// Never leave someone with a black HOME menu.
static void on_applet(AppletHookType what, void *arg) {
    (void)arg;
    if (dark && (what == AppletHookType_OnFocusState || what == AppletHookType_OnResume || what == AppletHookType_OnOperationMode)) light(true);
}

int main(void) {
    consoleInit(NULL);
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    PadState pad;
    padInitializeDefault(&pad);
    mkdir(FOLDER, 0777);

    Info info = {0};
    AppletType kind = appletGetAppletType();
    info.applet = kind != AppletType_Application && kind != AppletType_SystemApplication;
    static const SocketInitConfig net = {
        .tcp_tx_buf_size = 0x8000, .tcp_rx_buf_size = 0x40000, .tcp_tx_buf_max_size = 0x20000, .tcp_rx_buf_max_size = 0x80000,
        .udp_tx_buf_size = 0x2400, .udp_rx_buf_size = 0xA500, .sb_efficiency = 4, .num_bsd_sessions = 3, .bsd_service_type = BsdServiceType_User,
    };
    bool have_net = R_SUCCEEDED(socketInitialize(&net)), have_ip = R_SUCCEEDED(nifmInitialize(NifmServiceType_User));
    bool have_psm = R_SUCCEEDED(psmInitialize()), have_lbl = R_SUCCEEDED(lblInitialize());
    bool have_sound = R_SUCCEEDED(audoutInitialize());
    if (have_sound && R_FAILED(audoutStartAudioOut())) { audoutExit(); have_sound = false; }

    AppletHookCookie hook;
    appletHook(&hook, on_applet, NULL);
    appletSetMediaPlaybackState(true); // no dimming or sleeping by itself
    if (!info.applet) appletSetFocusHandlingMode(AppletFocusHandlingMode_NoSuspend);

    static Thread ts, tw;
    bool run_s = have_sound && R_SUCCEEDED(threadCreate(&ts, sound_thread, NULL, NULL, 0x40000, 0x20, 1));
    if (run_s && R_FAILED(threadStart(&ts))) { threadClose(&ts); run_s = false; }
    bool run_w = have_net && R_SUCCEEDED(threadCreate(&tw, web_thread, NULL, NULL, 0x40000, 0x2C, 2));
    if (run_w && R_FAILED(threadStart(&tw))) { threadClose(&tw); run_w = false; }

    static char text[8192];
    u64 drawn = 0;
    while (appletMainLoop()) {
        padUpdate(&pad);
        u64 down = padGetButtonsDown(&pad);
        if (dark && down) {
            light(true);
            down = 0; // that press only wakes the screen
        }
        if (down & HidNpadButton_Plus) break;
        if ((down & HidNpadButton_X) && have_lbl) light(false);
        u64 now = hw_micros();
        if (down || now - drawn > 300000) {
            drawn = now;
            info.pressed = down;
            info.dark = dark;
            info.gaps = atomic_load(&gaps);
            u32 ip = 0;
            if (!have_ip || R_FAILED(nifmGetCurrentIpAddress(&ip))) ip = 0;
            memcpy(info.ip, &ip, 4);
            PsmChargerType c = 0;
            if (have_psm) {
                psmGetRawBatteryChargePercentage(&info.battery);
                psmGetChargerType(&c);
            }
            info.charging = c != 0;
            size_t n = probe_screen(&info, text, sizeof text - 1);
            text[n] = 0;
            if (!dark) {
                fputs(text, stdout);
                if (!run_s) puts("\n  NO SOUND: the sound device didn't open.");
                if (!run_w) puts("\n  NO NETWORK: uploads can't start.");
                if (!have_lbl) puts("\n  The screen can't be turned off here.");
            }
        }
        if (dark) svcSleepThread(50000000ll); // nothing to draw
        else consoleUpdate(NULL);
    }
    if (dark) light(true);
    atomic_store(&quit, true);
    if (run_s) { threadWaitForExit(&ts); threadClose(&ts); }
    if (run_w) { threadWaitForExit(&tw); threadClose(&tw); }
    if (have_sound) { audoutStopAudioOut(); audoutExit(); }
    appletSetMediaPlaybackState(false);
    appletUnhook(&hook);
    if (have_lbl) lblExit();
    if (have_psm) psmExit();
    if (have_ip) nifmExit();
    if (have_net) socketExit();
    consoleExit(NULL);
    return 0;
}
