#include "coopnet.hpp"

#include <cassert>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <iostream>
#include <string>
#include <thread>

#ifndef _WIN32
#  include <sys/wait.h>
#  include <unistd.h>
#endif

#ifndef COOP_FORWARDER_BIN
#define COOP_FORWARDER_BIN "../server/target/release/coop-forwarder"
#endif

int main() {
#ifdef _WIN32
    std::cout << "Windows C++ smoke harness requires external coop-forwarder running.\n";
    return 0;
#else
    uint16_t port = 29451;
    pid_t pid = fork();
    if (pid == 0) {
        std::string bind_arg = "127.0.0.1:" + std::to_string(port);
        execl(COOP_FORWARDER_BIN, COOP_FORWARDER_BIN, "--bind", bind_arg.c_str(), nullptr);
        _exit(127);
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(200));

    {
        CoopNetTransport host("127.0.0.1", port, "prey-coop");
        CoopNetTransport client("127.0.0.1", port, "prey-coop");
        assert(host && client);

        assert(host.create_room(4, true, "Cpp Room", "mode=coop") != 0);
        std::string code;
        for (int i = 0; i < 100 && code.empty(); ++i) {
            host.tick();
            while (auto ev = host.poll_event()) {
                if (ev->type == COOPNET_EVENT_ROOM_CREATED) {
                    code = ev->room_code;
                }
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        assert(!code.empty());
        assert(client.join_room(code) != 0);

        bool connected = false;
        for (int i = 0; i < 200; ++i) {
            host.tick();
            client.tick();
            if (host.connection_state() == coopnet::ConnState::DirectP2P &&
                client.connection_state() == coopnet::ConnState::DirectP2P) {
                connected = true;
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        assert(connected);

        const std::string payload = "cpp-wrapper-ok";
        assert(client.send_packet(COOPNET_HOST_PEER_ID, payload.data(), payload.size()));

        bool got = false;
        for (int i = 0; i < 100 && !got; ++i) {
            host.tick();
            uint16_t from = 0;
            char buf[COOPNET_MAX_PAYLOAD_SIZE] = {};
            size_t n = host.poll_packet(from, buf, sizeof(buf));
            if (n > 0) {
                assert(std::string(buf, n) == payload);
                got = true;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        assert(got);
    }

    kill(pid, SIGTERM);
    waitpid(pid, nullptr, 0);
    std::cout << "C++17 wrapper smoke test passed!\n";
    return 0;
#endif
}
