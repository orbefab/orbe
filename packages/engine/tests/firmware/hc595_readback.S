; A sketch reads a 74HC595's serial output back through the SPI hardware: PB5 is SCK on SRCLK,
; PB3 MOSI on SER and PB4 MISO on QH', with PB2, SS, an output so the module stays master, PD2
; SRCLR high and PD3 OE low. In each of SPI modes 0 to 3, at a sixteenth of the clock, it sends
; 0xC1, 0x35 and 0x00, and sends the last two bytes it read on USART0 at 1 Mbaud.
; Data-space addresses, DS40002061B Table 31-1.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define UCSR0A 0xC0
#define UCSR0B 0xC1
#define UBRR0L 0xC4
#define UDR0 0xC6
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; SS high
sbi IO(PORTD),2         ; SRCLR high
ldi r16,0x0C            ; PD2 and PD3 out, OE low
out IO(DDRD),r16
ldi r16,0x2D            ; PB0, SS, MOSI and SCK out, PB4 in
out IO(DDRB),r16
ldi r16,0               ; 1 Mbaud at 16 MHz
sts UBRR0L,r16
ldi r16,0x08            ; TXEN0
sts UCSR0B,r16
ldi r20,0x51            ; SPE, MSTR and SPR0, mode 0
0: out IO(SPCR),r20
rcall wait              ; SCK settles at the mode's idle level
ldi r17,0xC1
rcall byte
ldi r17,0x35
rcall byte
rcall send
ldi r17,0x00
rcall byte
rcall send
rcall wait
subi r20,-4             ; the next mode, CPHA then CPOL
cpi r20,0x61
brne 0b
1: rjmp 1b
byte:
out IO(SPDR),r17
2: in r18,IO(SPSR)
sbrs r18,7
rjmp 2b
in r19,IO(SPDR)
ret
send:
lds r18,UCSR0A
sbrs r18,5
rjmp send
sts UDR0,r19
ret
; About 20 us at 16 MHz.
wait:
ldi r24,107
3: dec r24
brne 3b
ret
