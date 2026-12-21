#define _POSIX_C_SOURCE 200809L
#include "coopnet.h"

#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#  include <windows.h>
static void sleep_ms(unsigned ms) { Sleep(ms); }
#else
#  include <signal.h>
#  include <sys/wait.h>
#  include <time.h>
#  include <unistd.h>
static void sleep_ms(unsigned ms) {
    struct timespec ts;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (long)(ms % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}
#endif

#ifndef COOP_FORWARDER_BIN
#  define COOP_FORWARDER_BIN "../server/target/release/coop-forwarder"
#endif

static uint16_t pick_test_port(void) {
    return 29450;
}

#ifndef _WIN32
static pid_t spawn_server(uint16_t port) {
    pid_t pid = fork();
    if (pid == 0) {
        char bind_arg[64];
        snprintf(bind_arg, sizeof(bind_arg), "127.0.0.1:%u", (unsigned)port);
        execl(COOP_FORWARDER_BIN, COOP_FORWARDER_BIN, "--bind", bind_arg, (char *)NULL);
        perror("execl coop-forwarder failed");
        _exit(127);
    }
    sleep_ms(200);
    return pid;
}

static void stop_server(pid_t pid) {
    if (pid > 0) {
        kill(pid, SIGTERM);
        waitpid(pid, NULL, 0);
    }
}
#endif

static void tick_pair(coopnet_client_t *a, coopnet_client_t *b, unsigned ms) {
    for (unsigned elapsed = 0; elapsed < ms; elapsed += 10) {
        coopnet_tick(a);
        coopnet_tick(b);
        sleep_ms(10);
    }
}

static bool wait_for_room_created(coopnet_client_t *host, char out_code[COOPNET_ROOM_CODE_LEN + 1]) {
    coopnet_event_t ev;
    for (int i = 0; i < 200; ++i) {
        coopnet_tick(host);
        while (coopnet_poll_event(host, &ev)) {
            if (ev.type == COOPNET_EVENT_ROOM_CREATED) {
                memcpy(out_code, ev.room_code, COOPNET_ROOM_CODE_LEN + 1);
                return true;
            }
        }
        sleep_ms(10);
    }
    return false;
}

static bool exchange_packet(coopnet_client_t *host, coopnet_client_t *client,
                            const char *c2h, const char *h2c) {
    bool host_got = false;
    bool client_got = false;
    assert(coopnet_send_packet(client, COOPNET_HOST_PEER_ID, c2h, strlen(c2h)));

    for (int i = 0; i < 200 && !(host_got && client_got); ++i) {
        coopnet_tick(host);
        coopnet_tick(client);
        uint16_t from = 0;
        char buf[COOPNET_MAX_PAYLOAD_SIZE + 1];
        size_t n = coopnet_poll_packet(host, &from, buf, COOPNET_MAX_PAYLOAD_SIZE);
        if (n > 0) {
            buf[n] = '\0';
            assert(from != COOPNET_HOST_PEER_ID);
            assert(strcmp(buf, c2h) == 0);
            host_got = true;
            assert(coopnet_send_packet(host, from, h2c, strlen(h2c)));
        }
        n = coopnet_poll_packet(client, &from, buf, COOPNET_MAX_PAYLOAD_SIZE);
        if (n > 0) {
            buf[n] = '\0';
            assert(from == COOPNET_HOST_PEER_ID);
            assert(strcmp(buf, h2c) == 0);
            client_got = true;
        }
        sleep_ms(10);
    }
    return host_got && client_got;
}

static void test_lobby_and_isolation(uint16_t port) {
    printf("[1/5] Testing lobby listing, multi-game isolation, and ASCII whitelist...\n");
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = "127.0.0.1";
    cfg.server_port = port;
    cfg.game_id = "prey-coop";

    coopnet_client_t *host = coopnet_create(&cfg);
    assert(host != NULL);

    /* Reject disallowed characters client-side. */
    assert(coopnet_create_room(host, 4, true, "Bad!Name", "ok") == 0);
    assert(coopnet_create_room(host, 4, true, "Valid #1", "bad$desc") == 0);

    assert(coopnet_create_room(host, 4, true, "Prey Coop #1", "map=roadhouse?diff=2") != 0);
    char code[COOPNET_ROOM_CODE_LEN + 1] = {0};
    assert(wait_for_room_created(host, code));

    /* Same game sees the room. */
    coopnet_client_t *browser_prey = coopnet_create(&cfg);
    assert(coopnet_list_rooms(browser_prey, 0) != 0);
    bool saw_entry = false, saw_done = false;
    coopnet_event_t ev;
    for (int i = 0; i < 150 && !saw_done; ++i) {
        coopnet_tick(browser_prey);
        while (coopnet_poll_event(browser_prey, &ev)) {
            if (ev.type == COOPNET_EVENT_ROOM_LIST_ENTRY) {
                assert(strcmp(ev.room_info.room_code, code) == 0);
                assert(strcmp(ev.room_info.room_name, "Prey Coop #1") == 0);
                assert(strcmp(ev.room_info.description, "map=roadhouse?diff=2") == 0);
                saw_entry = true;
            } else if (ev.type == COOPNET_EVENT_ROOM_LIST_DONE) {
                assert(ev.total_rooms == 1);
                saw_done = true;
            }
        }
        sleep_ms(10);
    }
    assert(saw_entry && saw_done);

    /* Different game sees 0 rooms. */
    cfg.game_id = "cat-in-the-hat";
    coopnet_client_t *browser_other = coopnet_create(&cfg);
    assert(coopnet_list_rooms(browser_other, 0) != 0);
    bool other_done = false;
    for (int i = 0; i < 150 && !other_done; ++i) {
        coopnet_tick(browser_other);
        while (coopnet_poll_event(browser_other, &ev)) {
            assert(ev.type != COOPNET_EVENT_ROOM_LIST_ENTRY);
            if (ev.type == COOPNET_EVENT_ROOM_LIST_DONE) {
                assert(ev.total_rooms == 0);
                other_done = true;
            }
        }
        sleep_ms(10);
    }
    assert(other_done);

    /* Host updates ONLY description live; room_name and max_players must stay intact. */
    coopnet_room_update_t upd;
    memset(&upd, 0, sizeof(upd));
    upd.mask = COOPNET_UPDATE_DESCRIPTION;
    upd.description = "In-Game - Psychotronics";
    uint32_t upd_req = coopnet_update_room(host, &upd);
    assert(upd_req != 0);
    bool got_updated = false;
    for (int i = 0; i < 150 && !got_updated; ++i) {
        coopnet_tick(host);
        while (coopnet_poll_event(host, &ev)) {
            if (ev.type == COOPNET_EVENT_ROOM_UPDATED && ev.req_id == upd_req) {
                got_updated = true;
            }
        }
        sleep_ms(10);
    }
    assert(got_updated);

    assert(coopnet_list_rooms(browser_prey, 0) != 0);
    saw_entry = false;
    saw_done = false;
    for (int i = 0; i < 150 && !saw_done; ++i) {
        coopnet_tick(browser_prey);
        while (coopnet_poll_event(browser_prey, &ev)) {
            if (ev.type == COOPNET_EVENT_ROOM_LIST_ENTRY) {
                assert(strcmp(ev.room_info.room_code, code) == 0);
                assert(strcmp(ev.room_info.room_name, "Prey Coop #1") == 0);
                assert(ev.room_info.max_players == 4);
                assert(strcmp(ev.room_info.description, "In-Game - Psychotronics") == 0);
                saw_entry = true;
            } else if (ev.type == COOPNET_EVENT_ROOM_LIST_DONE) {
                assert(ev.total_rooms == 1);
                saw_done = true;
            }
        }
        sleep_ms(10);
    }
    assert(saw_entry && saw_done);

    coopnet_destroy(browser_other);
    coopnet_destroy(browser_prey);
    coopnet_destroy(host);
}

static void test_direct_p2p(uint16_t port) {
    printf("[2/5] Testing DirectP2P hole punching and payload exchange...\n");
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = "127.0.0.1";
    cfg.server_port = port;
    cfg.game_id = "rayman-coop";

    coopnet_client_t *host = coopnet_create(&cfg);
    coopnet_client_t *client = coopnet_create(&cfg);
    assert(host && client);

    assert(coopnet_create_room(host, 4, false, "Rayman Private", "") != 0);
    char code[COOPNET_ROOM_CODE_LEN + 1] = {0};
    assert(wait_for_room_created(host, code));
    assert(coopnet_join_room(client, code) != 0);

    bool both_direct = false;
    for (int i = 0; i < 200; ++i) {
        coopnet_tick(host);
        coopnet_tick(client);
        if (coopnet_get_connection_state(host) == COOPNET_STATE_DIRECT_P2P &&
            coopnet_get_connection_state(client) == COOPNET_STATE_DIRECT_P2P) {
            both_direct = true;
            break;
        }
        sleep_ms(10);
    }
    assert(both_direct);
    assert(exchange_packet(host, client, "p2p-ping", "p2p-pong"));

    coopnet_destroy(client);
    coopnet_destroy(host);
}

static void test_forced_relay_fallback(uint16_t port) {
    printf("[3/5] Testing forced relay mode (strict NAT simulation)...\n");
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = "127.0.0.1";
    cfg.server_port = port;
    cfg.game_id = "prey-coop";
    cfg.force_relay = true;

    coopnet_client_t *host = coopnet_create(&cfg);
    coopnet_client_t *client = coopnet_create(&cfg);
    assert(host && client);

    assert(coopnet_create_room(host, 4, false, "RelayRoom", "") != 0);
    char code[COOPNET_ROOM_CODE_LEN + 1] = {0};
    assert(wait_for_room_created(host, code));
    assert(coopnet_join_room(client, code) != 0);

    tick_pair(host, client, 150);
    assert(coopnet_get_connection_state(host) == COOPNET_STATE_RELAYED);
    assert(coopnet_get_connection_state(client) == COOPNET_STATE_RELAYED);
    assert(exchange_packet(host, client, "relay-ping", "relay-pong"));

    coopnet_destroy(client);
    coopnet_destroy(host);
}

static void test_background_p2p_upgrade(uint16_t port) {
    printf("[4/5] Testing automatic Relay -> DirectP2P background upgrade...\n");
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = "127.0.0.1";
    cfg.server_port = port;
    cfg.game_id = "prey-coop";
    cfg.punch_timeout_ms = 400;
    cfg.p2p_upgrade_window_ms = 10000;

    coopnet_client_t *host = coopnet_create(&cfg);
    coopnet_client_t *client = coopnet_create(&cfg);
    assert(host && client);

    /* Simulate temporary NAT block on P2P traffic. */
    coopnet_set_drop_p2p(host, true);
    coopnet_set_drop_p2p(client, true);

    assert(coopnet_create_room(host, 4, false, "UpgradeRoom", "") != 0);
    char code[COOPNET_ROOM_CODE_LEN + 1] = {0};
    assert(wait_for_room_created(host, code));
    assert(coopnet_join_room(client, code) != 0);

    /* Wait until both fall back to RELAYED after punch_timeout_ms (400ms). */
    tick_pair(host, client, 650);
    assert(coopnet_get_connection_state(host) == COOPNET_STATE_RELAYED);
    assert(coopnet_get_connection_state(client) == COOPNET_STATE_RELAYED);
    assert(exchange_packet(host, client, "relayed-before-upgrade", "relayed-ack"));

    /* Now lift P2P block and verify background upgrade to DIRECT_P2P. */
    coopnet_set_drop_p2p(host, false);
    coopnet_set_drop_p2p(client, false);

    bool upgraded = false;
    for (int i = 0; i < 400; ++i) {
        coopnet_tick(host);
        coopnet_tick(client);
        if (coopnet_get_connection_state(host) == COOPNET_STATE_DIRECT_P2P &&
            coopnet_get_connection_state(client) == COOPNET_STATE_DIRECT_P2P) {
            upgraded = true;
            break;
        }
        sleep_ms(10);
    }
    assert(upgraded);
    assert(exchange_packet(host, client, "direct-after-upgrade", "direct-ack"));

    coopnet_destroy(client);
    coopnet_destroy(host);
}

static void test_control_retry_timeout(void) {
    printf("[5/5] Testing reliable control retry -> COOPNET_ERR_TIMEOUT...\n");
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = "127.0.0.1";
    cfg.server_port = 29499; /* unused port */
    cfg.game_id = "prey-coop";

    coopnet_client_t *c = coopnet_create(&cfg);
    assert(c != NULL);
    uint32_t req_id = coopnet_list_rooms(c, 0);
    assert(req_id != 0);

    bool got_timeout = false;
    coopnet_event_t ev;
    for (int i = 0; i < 300 && !got_timeout; ++i) {
        coopnet_tick(c);
        while (coopnet_poll_event(c, &ev)) {
            if (ev.type == COOPNET_EVENT_ERROR) {
                assert(ev.req_id == req_id);
                assert(ev.error == COOPNET_ERR_TIMEOUT);
                got_timeout = true;
            }
        }
        sleep_ms(10);
    }
    assert(got_timeout);
    coopnet_destroy(c);
}

static void test_endpoint_discovery_json(void) {
    printf("[6/7] Testing endpoint JSON parser and override file...\n");
    const char *sample =
        "{\"version\":1,\"servers\":[{\"region\":\"eu-example\",\"host\":\"198.51.100.10\",\"port\":27800}]}";
    char host[128] = {0};
    uint16_t port = 0;
    assert(coopnet_parse_endpoint_json(sample, host, sizeof(host), &port));
    assert(strcmp(host, "198.51.100.10") == 0);
    assert(port == 27800);
    assert(!coopnet_parse_endpoint_json("{\"host\":\"bad host!\"}", host, sizeof(host), &port));

    /* Override file: IPv4 and bracketed IPv6 */
    const char *ov_path = "/tmp/coopnet_ov_test.txt";
    FILE *fp = fopen(ov_path, "w");
    assert(fp != NULL);
    fputs("# comment line\n198.51.100.42:27801\n", fp);
    fclose(fp);
    assert(coopnet_read_override_file(ov_path, host, sizeof(host), &port));
    assert(strcmp(host, "198.51.100.42") == 0 && port == 27801);

    fp = fopen(ov_path, "w");
    assert(fp != NULL);
    fputs("[2001:db8::1]:27802\n", fp);
    fclose(fp);
    assert(coopnet_read_override_file(ov_path, host, sizeof(host), &port));
    assert(strcmp(host, "2001:db8::1") == 0 && port == 27802);
    remove(ov_path);
}

extern bool cn_ed25519_verify(const uint8_t pubkey[32], const uint8_t *msg, size_t msg_len, const uint8_t sig[64]);

static void test_ed25519_verify(void) {
    printf("[7/7] Testing C11 Ed25519 verify (RFC 8032 vector 1)...\n");
    uint8_t pk[32];
    assert(coopnet_parse_hex_pubkey("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", pk));
    static const char *sig_hex =
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
    uint8_t sig[64];
    for (int i = 0; i < 64; ++i) {
        unsigned v = 0;
        sscanf(sig_hex + i * 2, "%2x", &v);
        sig[i] = (uint8_t)v;
    }
    assert(cn_ed25519_verify(pk, (const uint8_t *)"", 0, sig));
    sig[0] ^= 1;
    assert(!cn_ed25519_verify(pk, (const uint8_t *)"", 0, sig));
}

int main(void) {
#ifdef _WIN32
    printf("Windows E2E harness requires external coop-forwarder running.\n");
    return 0;
#else
    uint16_t port = pick_test_port();
    pid_t srv = spawn_server(port);
    assert(srv > 0);

    test_lobby_and_isolation(port);
    test_direct_p2p(port);
    test_forced_relay_fallback(port);
    test_background_p2p_upgrade(port);

    stop_server(srv);
    test_control_retry_timeout();
    test_endpoint_discovery_json();
    test_ed25519_verify();
    printf("All C11 client E2E tests passed!\n");
    return 0;
#endif
}
