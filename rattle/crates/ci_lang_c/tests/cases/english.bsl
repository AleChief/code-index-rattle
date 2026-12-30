&AtClient
Async Procedure AskUser() Export
    Answer = Await DoQueryBoxAsync("Go?");
EndProcedure

Асинх Функция ПолучитьДанные()
    Возврат Ждать ЗагрузитьДанные();
КонецФункции

&AtServerNoContext
FUNCTION Mixed(Val A, B = 1) EXPORT
    If A Then Return Catalogs.Items.FindByCode(A); ElsIf B Then Message("x"); EndIf;
    For I = 0 To Count() Do Work(I); EndDo;
    Return New("Structure", Keys());
endfunction

Procedure Sync()
    Message("async");
EndProcedure
