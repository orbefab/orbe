; Eight pixels on PD6, each 0,158,200, whose first bit is a 1. PD2 and PD3 wired to ground choose
; what the pin, low at first, does before that bit.
; None: it floats for 5 ms with the pull-ups off, and turns on high as the first bit.
; PD2: it drives high for 5 ms, then low for 40 us, as a sketch that sets the pin before `begin`.
; PD3: it is an input with its pull-up for 5 ms, then drives low for 40 us.
; Data-space addresses, DS40002061B Table 31-1.
#define PIND 0x29
#define DDRD 0x2A
#define PORTD 0x2B
#define MCUCR 0x55
#define PUD 4
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
ldi r20,0x4C            ; PD6 high, with the pull-ups of PD2 and PD3
ldi r21,0x0C            ; PD6 low
out IO(PORTD),r21
sbi IO(DDRD),6
rcall wait
in r17,IO(PIND)
sbrs r17,2
rjmp high
sbrs r17,3
rjmp pulled
ldi r16,1<<PUD
out IO(MCUCR),r16
cbi IO(DDRD),6
rcall wait
out IO(PORTD),r20
ldi r19,8
ldi r16,0x9E<<1&0xFF    ; the bits after the first
ldi r18,7
sbi IO(DDRD),6          ; the first bit, 13 cycles high
rjmp .
rjmp .
rjmp .
rjmp .
rjmp .
nop
nop
out IO(PORTD),r21
ldi r17,0
out IO(MCUCR),r17      ; the pull-ups again
rcall bits
rjmp rest
high:
out IO(PORTD),r20
rcall wait
rjmp low
pulled:
cbi IO(DDRD),6
out IO(PORTD),r20
rcall wait
sbi IO(DDRD),6
low:
out IO(PORTD),r21
ldi r18,213             ; 40 us
1: dec r18
brne 1b
ldi r19,8
pixel:
ldi r16,0x9E
rcall byte
rest:
ldi r16,0
rcall byte
ldi r16,0xC8
rcall byte
dec r19
brne pixel
1: rjmp 1b
; r16 most significant bit first: a 0 is 5 cycles high, 312 ns, and a 1 is 13, 812 ns.
byte:
ldi r18,8
bits:
out IO(PORTD),r20
nop
nop
nop
sbrs r16,7
out IO(PORTD),r21
lsl r16
rjmp .
rjmp .
rjmp .
out IO(PORTD),r21
nop
dec r18
brne bits
ret
; 5 ms.
wait:
ldi r24,lo8(20000)
ldi r25,hi8(20000)
1: sbiw r24,1
brne 1b
ret
