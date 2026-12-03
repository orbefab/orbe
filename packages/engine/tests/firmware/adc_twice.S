; Converts ADC0 against AVCC twice, left adjusted, and drives each code's top
; eight bits on PD7 to PD0 as it completes. ADEN rises before the first
; conversion, so that one is the 25-clock first conversion and the second is a
; 13-clock one. PB0 rises just before the first start and PB1 just before the
; second. Data-space addresses, DS40002061B Table 31-1. ADMUX and ADCSRA,
; §24.9. Cycle counts, DS40002198B, AVRe column.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define ADCH 0x79
#define ADCSRA 0x7A
#define ADMUX 0x7C
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
ldi r16,0xFF
out IO(DDRB),r16
out IO(DDRD),r16
ldi r16,0x60            ; REFS = 01, AVCC. ADLAR. MUX = 0, ADC0.
sts ADMUX,r16
ldi r16,0x87            ; ADEN, prescaler /128.
sts ADCSRA,r16
ldi r16,0xC7            ; ADEN, ADSC, prescaler /128.
sbi IO(PORTB),0         ; 2
sts ADCSRA,r16          ; 2
1: lds r16,ADCSRA
sbrc r16,6              ; ADSC clears when the conversion completes.
rjmp 1b
lds r16,ADCH
out IO(PORTD),r16
ldi r16,0xC7
sbi IO(PORTB),1         ; 2
sts ADCSRA,r16          ; 2
2: lds r16,ADCSRA
sbrc r16,6
rjmp 2b
lds r16,ADCH
out IO(PORTD),r16
3: rjmp 3b
