; Waits 3 ms, then converts ADC0 against AVCC once and holds.
; Data-space addresses, DS40002061B Table 31-1. ADMUX and ADCSRA, §24.9.
#define ADCSRA 0x7A
#define ADMUX 0x7C
.section .text
.global main
main:
ldi r24,0xE0            ; 12,000 turns of 4 cycles at 16 MHz.
ldi r25,0x2E
1: sbiw r24,1
brne 1b
ldi r16,0x40            ; REFS = 01, AVCC. MUX = 0, ADC0.
sts ADMUX,r16
ldi r16,0xC7            ; ADEN, ADSC, prescaler /128.
sts ADCSRA,r16
2: rjmp 2b
