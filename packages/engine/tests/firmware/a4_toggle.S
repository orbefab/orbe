; PC4, a Nano's A4, as a plain output with the TWI off: low at cycle 2, then toggled every 100
; cycles. Data-space addresses, DS40002061B Table 31-1. Cycle counts, DS40002198B, AVRe column.
#define PINC 0x26
#define DDRC 0x27
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(DDRC),4          ; 2
toggle:
sbi IO(PINC),4          ; 2
; 2 + 1 + 3 * 31 - 1 + 3 + 2 = 100 a pass.
ldi r16,31              ; 1
1: dec r16              ; 1
brne 1b                 ; 2, then 1
nop                     ; 1
nop                     ; 1
nop                     ; 1
rjmp toggle             ; 2
