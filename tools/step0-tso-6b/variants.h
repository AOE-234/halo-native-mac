// name, needs the chip's switch, Intel float rules by the chip
#ifdef COUNT_CROSSINGS
V(order_count, 0)
#else
V(job1_software, 0) V(job1_switch, 1) V(job1_plain, 0) V(job1_plain_harness, 0)
V(plain_few, 0) V(plain_better, 0) V(switch_better, 1) V(solo_better, 0) V(solo_stopped, 0)
V(order_check, 0) V(order_halves, 0) V(order_barrier, 0) V(order_best, 0)
#endif
