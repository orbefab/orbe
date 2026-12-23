; A sketch drives a MAX7219 by toggling port pins and leaves the data pin an input with no pull-up
; for the first bits of each word: PB0 is the clock, PB1 the data and PB2 LOAD. The first word's
; four are its top four, which the part does not read, and the second word's five take in the top
; bit of its address. A wait of about 40 us follows each word.
; Data-space addresses, DS40002061B Table 31-1. MAX7219 registers, Tables 1 and 2.
#define DDRB 0x24
#define PORTB 0x25
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
ldi r16,0x05            ; PB0 and PB2 out
out IO(DDRB),r16
ldi r19,4
rcall word
ldi r19,5
rcall word
1: rjmp 1b
; The word 0x0C01, normal operation, its first r19 bits with the data pin an input.
word:
cbi IO(PORTB),2
cbi IO(DDRB),1
cbi IO(PORTB),1
ldi r16,0x01
ldi r17,0x0C
ldi r18,16
1: tst r19
brne 2f
sbi IO(DDRB),1
sbrc r17,7
sbi IO(PORTB),1
sbrs r17,7
cbi IO(PORTB),1
rjmp 3f
2: dec r19
3: sbi IO(PORTB),0
cbi IO(PORTB),0
lsl r16
rol r17
dec r18
brne 1b
sbi IO(PORTB),2
ldi r25,210
4: dec r25
brne 4b
ret
