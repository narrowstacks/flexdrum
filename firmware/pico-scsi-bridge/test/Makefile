# SPDX-License-Identifier: GPL-2.0-or-later
CC ?= cc
CFLAGS ?= -std=gnu11 -O2 -g -Wall -Wextra
UNDEFINED = -fsanitize=address,undefined -fno-sanitize-recover=all
SIM = bridge_sim.c ../src/bridge.c ../upstream/sc_pico_scsi.c
HEADERS = ../src/bridge.h ../upstream/sc_pico_scsi.h

test: bridge_sim test_scsi
	./test_scsi
	python3 -m pytest -q test_bridge.py

# The same tests with memory checks, then with race checks between the two cores.
sanitize: bridge_sim_address bridge_sim_thread
	BRIDGE_SIM=./bridge_sim_address python3 -m pytest -q test_bridge.py
	BRIDGE_SIM=./bridge_sim_thread python3 -m pytest -q test_bridge.py

bridge_sim: $(SIM) $(HEADERS)
	$(CC) $(CFLAGS) -I../src -I../upstream -o $@ $(SIM) -lpthread
bridge_sim_address: $(SIM) $(HEADERS)
	$(CC) $(CFLAGS) $(UNDEFINED) -I../src -I../upstream -o $@ $(SIM) -lpthread
bridge_sim_thread: $(SIM) $(HEADERS)
	$(CC) $(CFLAGS) -fsanitize=thread -I../src -I../upstream -o $@ $(SIM) -lpthread

# eigenshell's own tests of the bus code, on our copy of it.
test_scsi: ../upstream/test/test_scsi.c ../upstream/sc_pico_scsi.c $(HEADERS)
	$(CC) $(CFLAGS) -I../upstream -o $@ ../upstream/test/test_scsi.c ../upstream/sc_pico_scsi.c

clean:
	rm -rf bridge_sim bridge_sim_address bridge_sim_thread test_scsi __pycache__ .pytest_cache

.PHONY: test sanitize clean
