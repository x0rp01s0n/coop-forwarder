#include "coopnet.hpp"

#include <chrono>
#include <iostream>
#include <string>
#include <thread>

int main(int argc, char** argv) {
    if (argc < 4) {
        std::cout << "Usage:\n"
                  << "  " << argv[0] << " list <server_host> <port> [game_id]\n"
                  << "  " << argv[0] << " host <server_host> <port> [game_id]\n";
        return 1;
    }

    std::string mode = argv[1];
    std::string host = argv[2];
    uint16_t port = static_cast<uint16_t>(std::stoi(argv[3]));
    std::string game_id = (argc >= 5) ? argv[4] : "prey-coop";

    CoopNetTransport transport(host, port, game_id);
    if (!transport) {
        std::cerr << "Failed to initialize CoopNetTransport\n";
        return 1;
    }

    if (mode == "list") {
        transport.list_rooms(0);
        for (int i = 0; i < 100; ++i) {
            transport.tick();
            while (auto ev = transport.poll_event()) {
                if (ev->type == COOPNET_EVENT_ROOM_LIST_ENTRY) {
                    std::cout << ev->room_info.room_code << " | "
                              << static_cast<int>(ev->room_info.current_players) << "/"
                              << static_cast<int>(ev->room_info.max_players) << " | "
                              << ev->room_info.room_name << " | "
                              << ev->room_info.description << "\n";
                } else if (ev->type == COOPNET_EVENT_ROOM_LIST_DONE) {
                    std::cout << "Total public rooms: " << ev->total_rooms << "\n";
                    return 0;
                }
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(16));
        }
    } else if (mode == "host") {
        transport.create_room(4, true, "Prey Coop #1", "mode=story?diff=hard");
        for (int i = 0; i < 300; ++i) {
            transport.tick();
            while (auto ev = transport.poll_event()) {
                if (ev->type == COOPNET_EVENT_ROOM_CREATED) {
                    std::cout << "Room created: " << ev->room_code << "\n";
                }
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(16));
        }
    }
    return 0;
}
