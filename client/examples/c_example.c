#include "coopnet.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#  include <windows.h>
static void sleep_ms(unsigned ms) { Sleep(ms); }
#else
#  include <unistd.h>
static void sleep_ms(unsigned ms) { usleep(ms * 1000); }
#endif

static const char *state_name(coopnet_conn_state_t s) {
    switch (s) {
    case COOPNET_STATE_DISCONNECTED: return "Disconnected";
    case COOPNET_STATE_CONNECTING:   return "Connecting";
    case COOPNET_STATE_DIRECT_P2P:   return "DirectP2P";
    case COOPNET_STATE_RELAYED:      return "Relayed";
    default:                         return "Unknown";
    }
}

int main(int argc, char **argv) {
    if (argc < 4) {
        printf("Usage:\n");
        printf("  %s host <server_host> <port> [game_id]\n", argv[0]);
        printf("  %s join <server_host> <port> <ROOM_CODE> [game_id]\n", argv[0]);
        return 1;
    }

    const char *mode = argv[1];
    coopnet_config_t cfg;
    coopnet_config_init(&cfg);
    cfg.server_host = argv[2];
    cfg.server_port = (uint16_t)atoi(argv[3]);
    cfg.game_id = (strcmp(mode, "host") == 0 && argc >= 5) ? argv[4]
                : (strcmp(mode, "join") == 0 && argc >= 6) ? argv[5]
                : "rayman-coop";

    coopnet_client_t *client = coopnet_create(&cfg);
    if (!client) {
        fprintf(stderr, "Failed to create coopnet client\n");
        return 1;
    }

    if (strcmp(mode, "host") == 0) {
        coopnet_create_room(client, 4, true, "Rayman Coop Lobby", "map=intro?diff=normal");
    } else if (strcmp(mode, "join") == 0 && argc >= 5) {
        coopnet_join_room(client, argv[4]);
    } else {
        fprintf(stderr, "Invalid mode or missing room code\n");
        coopnet_destroy(client);
        return 1;
    }

    bool sent_ping = false;
    for (int i = 0; i < 600; ++i) {
        coopnet_tick(client);

        coopnet_event_t ev;
        while (coopnet_poll_event(client, &ev)) {
            if (ev.type == COOPNET_EVENT_ROOM_CREATED) {
                printf("Room created! Code: %s\n", ev.room_code);
            } else if (ev.type == COOPNET_EVENT_ROOM_JOINED) {
                printf("Joined room %s as peer %u (state: %s)\n",
                       ev.room_code, ev.peer_id, state_name(ev.state));
            } else if (ev.type == COOPNET_EVENT_PEER_JOINED) {
                printf("Peer %u joined (state: %s)\n", ev.peer_id, state_name(ev.state));
            } else if (ev.type == COOPNET_EVENT_PEER_STATE_CHANGED) {
                printf("Peer %u state -> %s\n", ev.peer_id, state_name(ev.state));
            } else if (ev.type == COOPNET_EVENT_ERROR) {
                printf("Server error: %d\n", (int)ev.error);
            }
        }

        if (!coopnet_is_host(client) && !sent_ping &&
            (coopnet_get_connection_state(client) == COOPNET_STATE_DIRECT_P2P ||
             coopnet_get_connection_state(client) == COOPNET_STATE_RELAYED)) {
            const char *msg = "hello from C client";
            coopnet_send_packet(client, COOPNET_HOST_PEER_ID, msg, strlen(msg));
            sent_ping = true;
        }

        uint16_t from = 0;
        char buf[COOPNET_MAX_PAYLOAD_SIZE + 1];
        size_t n = coopnet_poll_packet(client, &from, buf, COOPNET_MAX_PAYLOAD_SIZE);
        if (n > 0) {
            buf[n] = '\0';
            printf("[from peer %u via %s] %s\n",
                   from, state_name(coopnet_get_peer_state(client, from)), buf);
            if (coopnet_is_host(client)) {
                const char *reply = "pong from C host";
                coopnet_send_packet(client, from, reply, strlen(reply));
            }
        }

        sleep_ms(16);
    }

    coopnet_destroy(client);
    return 0;
}
